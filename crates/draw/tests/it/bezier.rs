//! `BezierOverlay`: the pure path operations, and the overlay's pointer, keyboard and tools through the public API.

use craft_behavior::geometry::{SnapKind, SnapOptions, SnapTarget, SnapTargets};
use craft_behavior::kurbo::{ParamCurve as _, Point, Size, Vec2};
use craft_behavior::{CanvasView, EditEvent, PartKey};
use craft_draw::ui::{
    AnchorDelete, AnchorTool, AnchorsShown, BezierHit, BezierOverlay, BezierTool, EditPath, EditSubpath, HandleSide, HandleStyle, HandlesShown, Knot,
    KnotRef, PathEdit, PathMode, PathOptionsSettings, PathSelection, PathTool, PenMode, SegmentMark, SubpathAnchors,
};
use craft_keymap::Mods;
use craft_ui::canvas::{Canvas, Guide, Momentary, NavigationOptions, Snap, ToolHost, tool_pass};
use craft_ui::canvas_controls::Guides;
use craft_ui::contract::{Bind, Props as _, Show as _, ShowContainer as _};
use craft_ui::primitives::cancel_press_of;
use craft_ui::runtime::access::Role;
use craft_ui::testing::{Fixture, pointer, trial};
use egui::{Id, Pos2, Vec2 as ScreenVec, vec2};
use std::cell::RefCell;
use std::rc::Rc;

fn p(x: f64, y: f64) -> Point {
    Point::new(x, y)
}

fn kr(knot: usize) -> KnotRef {
    KnotRef::new(0, knot)
}

fn near(a: Point, b: Point) -> bool {
    a.distance(b) < 1e-9
}

// ---- the pure operations ----

fn ops_path(sub: EditSubpath) -> EditPath {
    EditPath::new(7, vec![sub])
}

// A curve split at t = 0.3 draws the same curve (sampled); a straight segment gets a corner on the cubic's point at
// t; t of 0, 1 or NaN is refused and changes nothing.
#[trial]
fn edit_subpath_insert_at_splits_a_curve_without_changing_it() {
    let mut sp = EditSubpath::new(vec![Knot::smooth(p(0.0, 0.0), p(30.0, 60.0)), Knot::smooth(p(100.0, 0.0), p(130.0, -20.0))], false);
    let before = sp.segment(0).unwrap();
    assert_eq!(sp.insert_at(0, 0.3), Some(1));
    assert_eq!(sp.knots.len(), 3);
    assert!(near(sp.knots[1].anchor, before.eval(0.3)));
    let (a, b) = (sp.segment(0).unwrap(), sp.segment(1).unwrap());
    for i in 0..=10 {
        let s = f64::from(i) / 10.0;
        assert!(near(a.eval(s), before.eval(0.3 * s)));
        assert!(near(b.eval(s), before.eval(0.3 + 0.7 * s)));
    }

    let mut line = EditSubpath::new(vec![Knot::corner(p(0.0, 0.0)), Knot::corner(p(100.0, 0.0))], false);
    let at = line.segment(0).unwrap().eval(0.3);
    assert_eq!(line.insert_at(0, 0.3), Some(1));
    assert!(near(line.knots[1].anchor, at));
    assert!(!line.knots[1].smooth);

    let snapshot = sp.clone();
    for t in [0.0, 1.0, f64::NAN] {
        assert_eq!(sp.insert_at(0, t), None);
    }
    assert_eq!(sp.insert_at(5, 0.5), None);
    assert_eq!(sp, snapshot);
}

// Removing an inner knot joins its neighbours with the previous out and next in handles; a closed subpath stays
// closed; removing the only knot leaves an empty subpath.

// A corner square: toggling a knot makes it smooth and the segments around it curve; toggling again retracts its
// handles.

// `InsertCurvature` on a straight segment adds a smooth knot moved by `by` and reflows.

// MoveAnchors, MoveHandle (smooth and alone), BendSegment (straight and curved), Convert give PhotoCraft's kernel
// results; a wrong key or index changes nothing and returns false.
#[trial]
fn path_edit_pull_anchor_inserts_and_pulls_out_the_handles() {
    let straight = || ops_path(EditSubpath::new(vec![Knot::corner(p(0.0, 0.0)), Knot::corner(p(100.0, 0.0))], false));
    let mut path = straight();
    assert!(PathEdit::pull_anchor(7, kr(0), 0.5, p(50.0, 30.0), None).apply(&mut path));
    let k = path.subpaths[0].knots[1];
    assert!(near(k.anchor, p(50.0, 0.0)) && near(k.out_ctrl, p(50.0, 30.0)) && near(k.in_ctrl, p(50.0, -30.0)) && k.smooth, "{k:?}");
    let mut path = straight();
    assert!(PathEdit::pull_anchor(7, kr(0), 0.5, p(50.0, 30.0), Some(p(80.0, 0.0))).apply(&mut path));
    let k = path.subpaths[0].knots[1];
    assert!(near(k.in_ctrl, p(80.0, 0.0)) && !k.smooth, "{k:?}");
    for bad in [
        PathEdit::pull_anchor(7, kr(0), 0.5, p(f64::NAN, 0.0), None),
        PathEdit::pull_anchor(7, kr(0), 0.5, p(1.0, 1.0), Some(p(0.0, f64::INFINITY))),
        PathEdit::pull_anchor(7, kr(0), 1.5, p(1.0, 1.0), None),
        PathEdit::pull_anchor(7, kr(4), 0.5, p(1.0, 1.0), None),
        PathEdit::pull_anchor(7, KnotRef::new(3, 0), 0.5, p(1.0, 1.0), None),
    ] {
        let mut path = straight();
        assert!(!bad.apply(&mut path), "{bad:?}");
        assert_eq!(path, straight());
    }
}

#[trial]
fn path_edit_apply_matches_the_kernel_for_every_existing_edit() {
    let base = || {
        ops_path(EditSubpath::new(
            vec![Knot::smooth(p(0.0, 0.0), p(20.0, 0.0)), Knot::smooth(p(100.0, 0.0), p(120.0, 0.0)), Knot::corner(p(100.0, 80.0))],
            false,
        ))
    };
    let mut ep = base();
    let by = Vec2::new(5.0, 7.0);
    assert!(PathEdit::move_anchors(7, vec![kr(1), kr(1)], by).apply(&mut ep));
    assert_eq!(ep.subpaths[0].knots[1].anchor, p(105.0, 7.0));
    assert_eq!(ep.subpaths[0].knots[1].out_ctrl, p(125.0, 7.0));

    let mut ep = base();
    let to = p(0.0, 30.0);
    let h = PathEdit::move_handle(7, kr(0), HandleSide::Out, to, false);
    assert!(h.apply(&mut ep));
    let k = ep.subpaths[0].knots[0];
    assert_eq!(k.out_ctrl, to);
    assert!(near(k.in_ctrl, p(0.0, -20.0)));
    let mut ep = base();
    let h = PathEdit::move_handle(7, kr(0), HandleSide::Out, to, true);
    assert!(h.apply(&mut ep));
    assert!(!ep.subpaths[0].knots[0].smooth);
    assert_eq!(ep.subpaths[0].knots[0].in_ctrl, p(-20.0, 0.0));

    let mut ep = base();
    let before = ep.subpaths[0].segment(0).unwrap().eval(0.5);
    let bend = PathEdit::bend_segment(7, kr(0), 0.5, Vec2::new(0.0, 10.0));
    assert!(bend.apply(&mut ep));
    assert!(near(ep.subpaths[0].segment(0).unwrap().eval(0.5), before + Vec2::new(0.0, 10.0)));
    let mut ep = base();
    let bend = PathEdit::bend_segment(7, kr(1), 0.5, Vec2::new(0.0, 10.0));
    ep.subpaths[0].knots[1].out_ctrl = ep.subpaths[0].knots[1].anchor;
    ep.subpaths[0].knots[1].in_ctrl = ep.subpaths[0].knots[1].anchor;
    assert!(bend.apply(&mut ep));
    assert_eq!(ep.subpaths[0].knots[1].anchor, p(100.0, 10.0));
    assert_eq!(ep.subpaths[0].knots[2].anchor, p(100.0, 90.0));

    let mut ep = base();
    assert!(PathEdit::convert(7, kr(0), None, false).apply(&mut ep));
    assert_eq!(ep.subpaths[0].knots[0], Knot::corner(p(0.0, 0.0)));
    assert!(PathEdit::convert(7, kr(2), Some(p(110.0, 80.0)), false).apply(&mut ep));
    assert_eq!(ep.subpaths[0].knots[2], Knot::smooth(p(100.0, 80.0), p(110.0, 80.0)));

    let mut ep = base();
    let untouched = base();
    let edits = [
        PathEdit::move_anchors(8, vec![kr(0)], by),
        PathEdit::move_anchors(7, vec![kr(0), kr(9)], by),
        PathEdit::move_handle(7, KnotRef::new(3, 0), HandleSide::In, to, false),
        PathEdit::bend_segment(7, kr(2), 0.5, by),
        PathEdit::convert(7, kr(5), None, false),
        PathEdit::toggle_curvature(7, kr(5)),
        PathEdit::insert_curvature(7, kr(0), 0.0, by),
        PathEdit::insert_anchor(7, kr(5), 0.5, by),
    ];
    for e in edits {
        assert!(!e.apply(&mut ep));
        assert_eq!(ep, untouched);
    }
}

// `Convert` with `alone` (⌥ held at the press of Convert Point on a corner anchor, PhotoCraft #12740): the out
// handle goes to `out`, the in handle stays where it is and the knot is not smooth; `None` ignores the flag.
#[trial]
fn path_edit_convert_alone_moves_only_the_out_handle() {
    // The issue's measured closed corner square.
    let square = || {
        ops_path(EditSubpath::new(
            [(100.0, 300.0), (300.0, 300.0), (300.0, 500.0), (100.0, 500.0)].map(|(x, y)| Knot::corner(p(x, y))).to_vec(),
            true,
        ))
    };
    let mut ep = square();
    assert!(PathEdit::convert(7, kr(1), Some(p(350.0, 330.0)), true).apply(&mut ep));
    let k = ep.subpaths[0].knots[1];
    assert!(near(k.out_ctrl, p(350.0, 330.0)) && near(k.in_ctrl, p(300.0, 300.0)) && !k.smooth, "{k:?}");
    assert_eq!(ep.subpaths[0].knots[0], Knot::corner(p(100.0, 300.0)), "the closed subpath's neighbour is untouched");
    assert_eq!(ep.subpaths[0].knots[2], Knot::corner(p(300.0, 500.0)), "and so is the other one");
    // Moving either handle afterwards moves only that one (the Done-when's follow-up): the knot is not smooth.
    assert!(PathEdit::move_handle(7, kr(1), HandleSide::In, p(280.0, 300.0), false).apply(&mut ep));
    let k = ep.subpaths[0].knots[1];
    assert!(near(k.in_ctrl, p(280.0, 300.0)) && near(k.out_ctrl, p(350.0, 330.0)), "{k:?}");

    // A corner whose in handle is already pulled out keeps it.
    let mut ep = square();
    ep.subpaths[0].knots[1].in_ctrl = p(300.0, 340.0);
    assert!(PathEdit::convert(7, kr(1), Some(p(350.0, 330.0)), true).apply(&mut ep));
    let k = ep.subpaths[0].knots[1];
    assert!(near(k.in_ctrl, p(300.0, 340.0)) && near(k.out_ctrl, p(350.0, 330.0)) && !k.smooth, "{k:?}");

    // `None` ignores the flag: still a corner with both handles retracted.
    let mut ep = square();
    ep.subpaths[0].knots[1].in_ctrl = p(300.0, 340.0);
    assert!(PathEdit::convert(7, kr(1), None, true).apply(&mut ep));
    assert_eq!(ep.subpaths[0].knots[1], Knot::corner(p(300.0, 300.0)));

    // Without the flag today's mirrored smooth pair (guard: passes before and after the change).
    let mut ep = square();
    assert!(PathEdit::convert(7, kr(1), Some(p(350.0, 330.0)), false).apply(&mut ep));
    assert_eq!(ep.subpaths[0].knots[1], Knot::smooth(p(300.0, 300.0), p(350.0, 330.0)));

    // A knot that does not exist, and a wrong key: false, nothing changes.
    let mut ep = square();
    let before = ep.clone();
    assert!(!PathEdit::convert(7, kr(9), Some(p(350.0, 330.0)), true).apply(&mut ep));
    assert!(!PathEdit::convert(8, kr(1), Some(p(350.0, 330.0)), true).apply(&mut ep));
    assert_eq!(ep, before);
}

// ---- the overlay on a canvas ----

#[derive(Debug, Clone, Copy, PartialEq)]
enum Seen {
    Begin,
    Update,
    Commit,
    Cancel,
    Set,
}

struct State {
    paths: Vec<EditPath>,
    selection: PathSelection,
    guides: Vec<Guide>,
    snap: Option<Snap>,
    tool: BezierTool,
    handles: HandlesShown,
    anchors: AnchorsShown,
    segment_mark: SegmentMark,
    /// The Path Options the overlay draws with.
    options: PathOptionsSettings,
    body_drag: bool,
    pressed_empty: bool,
    constrain: bool,
    hidden_anchor_move: bool,
    rotation: f64,
    flip: bool,
    /// The canvas shows a document and keeps the view it reports, so page keys move it.
    pans: bool,
    /// The canvas's precise cursors (Preferences > Cursors > Other Cursors).
    precise: bool,
    view: Option<CanvasView>,
    id: Id,
    seen: Vec<Seen>,
    changes: Vec<PathEdit>,
    inserts: Vec<(u64, KnotRef, f64)>,
    deletes: Vec<AnchorDelete>,
    hover: Option<BezierHit>,
    /// Passes that reported a selection and no edit event.
    lone_selects: usize,
    /// Presses the overlay left to the canvas's tool.
    tool_clicks: usize,
    /// The anchor tool the canvas runs under the overlay, if any.
    canvas_tool: Option<PathTool>,
    /// Resolves this selected tool each pass, as an app does, retaining its cursor origin.
    resolved_from: Option<PathTool>,
    /// Whether the host says a pen draft is open ([`BezierOverlay::drawing`]), if it does.
    drawing: Option<bool>,
    /// The app-owned momentary navigation set, enabled by tests that exercise Space-to-Hand routing.
    momentary: Option<Momentary>,
    /// Passes in which that tool ran a gesture.
    tool_gestures: usize,
    /// The overlay's secondary clicks on a part of a path.
    contexts: Vec<(BezierHit, Pos2)>,
    /// The overlay's secondary clicks on empty canvas.
    empty_contexts: Vec<Pos2>,
    /// The canvas menu requests of the tool under the overlay.
    host_contexts: Vec<Pos2>,
    /// The revision of the paths the overlay is given, if any.
    revision: Option<u64>,
    /// The overlay only displays the paths ([`BezierOverlay::display`]).
    display: bool,
    /// The paths the binding's reset restores, if any.
    reset: Option<Vec<EditPath>>,
    /// The overlay's Convert anchor reach in device pixels, if set.
    anchor_reach_px: Option<f32>,
    /// The overlay's Convert ⌥ on a segment takes its subpath.
    alt_takes_subpath: bool,
}

struct Harness {
    fixture: Fixture,
    state: Rc<RefCell<State>>,
}

/// Path 1: an open subpath of four anchors: a straight segment, then two curved ones.
fn path_a() -> EditPath {
    let knots = vec![
        Knot::corner(p(60.0, 60.0)),
        Knot::corner(p(160.0, 60.0)),
        Knot::new(p(260.0, 60.0), p(230.0, 20.0), p(290.0, 100.0), true),
        Knot::corner(p(340.0, 160.0)),
    ];
    EditPath::new(1, vec![EditSubpath::new(knots, false)])
}

/// Path 2, drawn after path 1: a closed square and an open line.
fn path_b() -> EditPath {
    let square = [(60.0, 200.0), (140.0, 200.0), (140.0, 260.0), (60.0, 260.0)].map(|(x, y)| Knot::corner(p(x, y)));
    let line = [(200.0, 220.0), (260.0, 260.0)].map(|(x, y)| Knot::corner(p(x, y)));
    let subpaths = vec![EditSubpath::new(square.to_vec(), true), EditSubpath::new(line.to_vec(), false)];
    EditPath::new(2, subpaths).colored(Some(craft_theme::Srgba::rgb(0.9, 0.43, 0.08)))
}

fn kind(event: &EditEvent<Vec<EditPath>>) -> Seen {
    match event {
        EditEvent::Begin { .. } => Seen::Begin,
        EditEvent::Update { .. } => Seen::Update,
        EditEvent::Commit { .. } => Seen::Commit,
        EditEvent::Cancel { .. } => Seen::Cancel,
        _ => Seen::Set,
    }
}

fn harness(paths: Vec<EditPath>) -> Harness {
    harness_with(paths, false)
}

fn harness_with(paths: Vec<EditPath>, pans: bool) -> Harness {
    let state = Rc::new(RefCell::new(State {
        paths,
        selection: PathSelection::default(),
        guides: Vec::new(),
        snap: None,
        tool: BezierTool::Direct,
        handles: HandlesShown::Selected,
        anchors: AnchorsShown::All,
        segment_mark: SegmentMark::HandlesOnly,
        options: PathOptionsSettings::default(),
        body_drag: false,
        pressed_empty: false,
        constrain: false,
        hidden_anchor_move: false,
        rotation: 0.0,
        flip: false,
        pans,
        precise: false,
        view: None,
        id: Id::NULL,
        seen: Vec::new(),
        changes: Vec::new(),
        inserts: Vec::new(),
        deletes: Vec::new(),
        hover: None,
        lone_selects: 0,
        tool_clicks: 0,
        canvas_tool: None,
        resolved_from: None,
        drawing: None,
        momentary: None,
        tool_gestures: 0,
        contexts: Vec::new(),
        empty_contexts: Vec::new(),
        host_contexts: Vec::new(),
        revision: None,
        display: false,
        reset: None,
        anchor_reach_px: None,
        alt_takes_subpath: false,
    }));
    let shown = Rc::clone(&state);
    let mut fixture = Fixture::new(move |ui| {
        let mut held = shown.borrow_mut();
        let st = &mut *held;
        let room = ui.available_rect_before_wrap();
        let view = match st.view.filter(|_| st.pans) {
            Some(mut kept) => {
                kept.rect = room;
                kept
            }
            None => {
                CanvasView::new(room, p(f64::from(room.width()) / 2.0, f64::from(room.height()) / 2.0), 1.0).rotation(st.rotation).flip_x(st.flip)
            }
        };
        st.view = Some(view);
        let selection = st.selection.clone();
        let canvas_id = ui.scope_id().with("document canvas");
        let canvas = Canvas::new("Document").id(canvas_id).view(view).precise_cursors(st.precise);
        let canvas = if st.pans { canvas.document(Size::new(4000.0, 4000.0)) } else { canvas };
        let canvas = match &st.snap {
            Some(snap) => canvas.snap(snap.clone()),
            None => canvas,
        };
        let mut reply = None;
        let canvas = canvas.show(ui, |ui, body| {
            // The guides lie under the paths: a stack position hides the levels of the ones below it.
            if !st.guides.is_empty() {
                Guides::new("Guides", canvas_id, Bind::bound(&mut st.guides)).interactive(true).show_at(ui, body.rect);
            }
            let overlay = if st.display {
                BezierOverlay::display("Paths", &st.paths, &selection)
            } else {
                let bind = Bind::bound(&mut st.paths);
                let bind = match st.reset.clone() {
                    Some(reset) => bind.reset(reset),
                    None => bind,
                };
                BezierOverlay::new("Paths", bind, &selection)
            };
            let overlay = match st.revision {
                Some(revision) => overlay.revision(revision),
                None => overlay,
            };
            let tool =
                st.resolved_from.map_or(st.tool, |source| PathMode::resolve(source, craft_ui::runtime::pointer::mods(ui.ctx()), false, true).bezier);
            let overlay = match st.resolved_from {
                Some(source) => overlay.cursor_tool(source),
                None => overlay,
            };
            let overlay = match st.drawing {
                Some(drawing) => overlay.drawing(drawing),
                None => overlay,
            };
            let overlay = overlay
                .tool(tool)
                .handles(st.handles)
                .anchors(st.anchors)
                .segment_mark(st.segment_mark)
                .path_options(&st.options)
                .body_drag(st.body_drag)
                .constrain_path_dragging(st.constrain)
                .hidden_anchor_move(st.hidden_anchor_move)
                .alt_takes_subpath(st.alt_takes_subpath);
            let output = match st.anchor_reach_px {
                Some(px) => overlay.anchor_reach_px(px),
                None => overlay,
            }
            .show_at(ui, body.rect);
            if let (Some(tool), Some(pass)) = (st.canvas_tool, tool_pass(&body.env)) {
                let mut host = ToolHost::new();
                if let Some(momentary) = st.momentary.as_mut() {
                    host = host.momentary(momentary);
                }
                reply = Some(host.run(ui, &pass, &mut AnchorTool::new(tool)));
            }
            output
        });
        if canvas.output.click_at().is_some() {
            st.tool_clicks += 1;
        }
        let tool_view = if let Some(reply) = reply {
            st.tool_gestures += usize::from(reply.gesture.is_some());
            st.host_contexts.extend(reply.context.map(|request| request.at));
            reply.view
        } else {
            None
        };
        if st.pans {
            st.view = tool_view.or(canvas.output.view).or(st.view);
        }
        let Some(output) = canvas.inner else { return };
        st.id = output.edit.response.id;
        // An edit changes the paths, so the host gives them a new revision.
        if !output.edit.events.is_empty() {
            st.revision = st.revision.map(|revision| revision + 1);
        }
        st.seen.extend(output.edit.events.iter().map(kind));
        st.hover = output.hover;
        st.pressed_empty |= output.pressed_empty;
        st.changes.extend(output.change);
        st.contexts.extend(output.context);
        st.empty_contexts.extend(output.context_empty);
        if let Some(select) = output.select {
            st.lone_selects += usize::from(output.edit.events.is_empty());
            st.selection = select;
        }
        if let Some((path, segment, t)) = output.insert {
            st.inserts.push((path, segment, t));
            if let Some(sub) = st.paths.iter_mut().find(|e| e.key == path).and_then(|e| e.subpaths.get_mut(segment.subpath)) {
                sub.insert_at(segment.knot, t);
            }
        }
        if let Some(delete) = output.delete {
            let (path, mut knots) = (delete.path, delete.anchors.clone());
            st.deletes.push(delete);
            knots.sort_by(|a, b| b.cmp(a));
            if let Some(entry) = st.paths.iter_mut().find(|e| e.key == path) {
                for k in knots {
                    if let Some(sub) = entry.subpaths.get_mut(k.subpath) {
                        sub.remove_knot(k.knot);
                    }
                }
            }
        }
    });
    fixture.settle();
    Harness { fixture, state }
}

fn two_paths() -> Harness {
    harness(vec![path_a(), path_b()])
}

impl Harness {
    /// Changes the state and shows a settled frame.
    fn update(&mut self, change: impl FnOnce(&mut State)) {
        change(&mut self.state.borrow_mut());
        self.fixture.settle();
    }

    fn screen(&self, at: Point) -> Pos2 {
        self.state.borrow().view.expect("shown").to_screen(at)
    }

    fn last_change(&self) -> Option<PathEdit> {
        self.state.borrow().changes.last().cloned()
    }

    fn press_at(&mut self, at: Pos2) {
        self.fixture.frame(vec![pointer::moved(at)]);
        self.fixture.frame_held(vec![pointer::press(at)]);
    }

    fn move_to(&mut self, at: Pos2) {
        self.fixture.frame(vec![pointer::moved(at)]);
    }

    fn release_at(&mut self, at: Pos2) {
        self.fixture.frame_held(vec![pointer::release(at)]);
        self.fixture.frame(Vec::new());
    }

    /// A drag over several frames: press, two moves, release.
    fn drag(&mut self, from: Pos2, by: ScreenVec) {
        self.press_at(from);
        self.move_to(from + by * 0.5);
        self.move_to(from + by);
        self.release_at(from + by);
    }
}

fn sel(path: u64, anchors: &[(usize, usize)]) -> PathSelection {
    PathSelection::new(Some(path), anchors.iter().map(|&(s, k)| KnotRef::new(s, k)).collect(), None)
}

/// A distance past any click slop.
const FAR: f32 = 20.0;

#[trial]
fn a_press_in_the_fill_moves_the_whole_path_only_when_body_drag_is_on() {
    let mut click = two_paths();
    click.update(|st| st.body_drag = true);
    let at = click.screen(p(100.0, 230.0));
    click.press_at(at);
    click.release_at(at);
    assert!(click.state.borrow().changes.is_empty());
    let mut h = two_paths();
    h.update(|st| st.body_drag = true);
    let at = h.screen(p(100.0, 230.0));
    h.drag(at, vec2(30.0, 10.0));
    let st = h.state.borrow();
    assert!(matches!(st.changes.last(), Some(PathEdit::MoveAnchors { path: 2, anchors, .. }) if anchors.len() == 6));
    assert_eq!((st.seen.first(), st.seen.last()), (Some(&Seen::Begin), Some(&Seen::Commit)));
    assert!(!st.pressed_empty);
    drop(st);
    let mut h = two_paths();
    let at = h.screen(p(100.0, 230.0));
    h.drag(at, vec2(30.0, 10.0));
    assert!(h.state.borrow().pressed_empty);
    assert!(h.state.borrow().changes.is_empty());
    let mut h = two_paths();
    h.update(|st| st.body_drag = true);
    let at = h.screen(p(100.0, 230.0));
    h.fixture.hold(egui::Modifiers::SHIFT);
    h.drag(at, vec2(30.0, 5.0));
    assert!(matches!(h.last_change(), Some(PathEdit::MoveAnchors { by, .. }) if by.y == 0.0));
    let mut h = two_paths();
    h.update(|st| st.body_drag = true);
    let at = h.screen(p(100.0, 230.0));
    h.press_at(at);
    h.move_to(at + vec2(20.0, 0.0));
    h.fixture.key(egui::Key::Escape, egui::Modifiers::NONE).settle();
    h.release_at(at + vec2(20.0, 0.0));
    assert!(h.state.borrow().seen.contains(&Seen::Cancel));
    assert!(!h.state.borrow().seen.contains(&Seen::Commit));
    for point in [p(60.0, 200.0), p(100.0, 200.0)] {
        let mut h = two_paths();
        h.update(|st| st.body_drag = true);
        let at = h.screen(point);
        h.drag(at, vec2(0.0, 20.0));
        assert!(!matches!(h.last_change(), Some(PathEdit::MoveAnchors { anchors, .. }) if anchors.len() == 6));
    }
    let mut h = harness(vec![path_a()]);
    h.update(|st| st.body_drag = true);
    let at = h.screen(p(200.0, 100.0));
    h.drag(at, vec2(20.0, 0.0));
    assert!(h.state.borrow().pressed_empty);
}

// With body drag on, a press outside every fill is still the Direct tool's marquee: the rectangle selects the anchors
// inside it on the path it sweeps, leaves the anchors outside it alone and moves nothing.
#[trial]
fn with_body_drag_on_a_drag_from_outside_the_fills_marquees_the_anchors_inside() {
    let mut h = two_paths();
    h.update(|st| st.body_drag = true);
    let from = h.screen(p(40.0, 180.0));
    let to = h.screen(p(150.0, 280.0));
    h.drag(from, to - from);
    let st = h.state.borrow();
    assert_eq!(st.selection.path, Some(2), "the swept path is the one edited: {:?}", st.selection);
    let square = [(0, 0), (0, 1), (0, 2), (0, 3)].map(|(s, k)| KnotRef::new(s, k));
    assert!(square.iter().all(|k| st.selection.anchors.contains(k)), "every anchor inside is selected: {:?}", st.selection);
    let line = [(1, 0), (1, 1)].map(|(s, k)| KnotRef::new(s, k));
    assert!(!line.iter().any(|k| st.selection.anchors.contains(k)), "the anchors outside are not: {:?}", st.selection);
    assert!(st.changes.is_empty(), "the marquee moves nothing: {:?}", st.changes);
}

// `hit_test` answers what a press takes, without a pass: the nearer of a handle end and an anchor, then segments, in a
// rotated and flipped view, as the overlay's own press does.
#[trial]
fn hit_test_matches_the_overlays_press_priority() {
    for (rotation, flip) in [(0.0, false), (40.0, true)] {
        let mut h = two_paths();
        h.update(|st| (st.rotation, st.flip, st.selection) = (rotation, flip, sel(1, &[(0, 2)])));
        let view = h.state.borrow().view.expect("shown");
        let test = |at: Pos2| {
            let st = h.state.borrow();
            BezierOverlay::hit_test(&st.paths, &st.selection, HandlesShown::Selected, &view, at, 6.0)
        };
        let handle = h.screen(p(290.0, 100.0));
        assert!(matches!(test(handle), Some(BezierHit::Handle { path: 1, knot, side: HandleSide::Out, .. }) if knot == kr(2)));
        assert!(matches!(test(h.screen(p(160.0, 60.0))), Some(BezierHit::Anchor { path: 1, knot, .. }) if knot == kr(1)));
        assert!(matches!(test(h.screen(p(110.0, 60.0))), Some(BezierHit::Segment { path: 1, segment, .. }) if segment == kr(0)));
        assert_eq!(test(h.screen(p(10.0, 10.0))), None);
        // The press on the handle drags it, as the test says.
        h.drag(handle, vec2(0.0, FAR));
        assert!(matches!(h.last_change(), Some(PathEdit::MoveHandle { side: HandleSide::Out, .. })), "{:?}", h.last_change());
    }
}

/// An open path whose second anchor has a short out handle, 4 points long, and whose third anchor has an out handle so
/// short that its end lies on the anchor on the screen, and an in handle that ends at `third_in`. Those three handles
/// are not retracted, so they show.
fn path_with_short_handles(third_in: Point) -> EditPath {
    let knots = vec![
        Knot::corner(p(60.0, 60.0)),
        Knot::new(p(160.0, 60.0), p(160.0, 60.0), p(164.0, 60.0), false),
        Knot::new(p(260.0, 60.0), third_in, p(260.000_001, 60.0), false),
        Knot::corner(p(340.0, 60.0)),
    ];
    EditPath::new(1, vec![EditSubpath::new(knots, false)])
}

/// What a press at `at` on [`path_with_short_handles`] with the third anchor's in handle ending at `third_in`, with only
/// anchor `knot` selected, takes: the answer of `hit_test` and the edit a drag from there makes. The selected anchor
/// shows its handles and the facing handles of its neighbors.
fn short_handle_press(third_in: Point, at: Point, knot: usize) -> (Option<BezierHit>, Option<PathEdit>) {
    let mut h = harness(vec![path_with_short_handles(third_in)]);
    h.update(|st| st.selection = sel(1, &[(0, knot)]));
    let view = h.state.borrow().view.expect("shown");
    let screen = h.screen(at);
    let hit = {
        let st = h.state.borrow();
        BezierOverlay::hit_test(&st.paths, &st.selection, HandlesShown::Selected, &view, screen, 6.0)
    };
    h.drag(screen, vec2(0.0, FAR));
    (hit, h.last_change())
}

// Anchors are drawn over handle ends: a press takes the anchor when the anchor is no farther than a handle end within
// reach, the anchor's own or another anchor's, and a press nearer the handle end still takes the handle. The overlay
// and `hit_test` agree.
#[trial]
fn a_press_takes_the_anchor_over_a_handle_end_no_nearer() {
    let moves = |edit: &Option<PathEdit>, knot: usize| matches!(edit, Some(PathEdit::MoveAnchors { path: 1, anchors, .. }) if anchors == &[kr(knot)]);
    let anchor = |hit: &Option<BezierHit>, at: usize| matches!(hit, Some(BezierHit::Anchor { path: 1, knot, .. }) if *knot == kr(at));

    // The third anchor's in handle ends far from the second anchor: only the second anchor's own out handle end, 4
    // points away, competes with it.
    let far = p(210.0, 20.0);
    // Nearer the anchor than its out handle end.
    let (hit, edit) = short_handle_press(far, p(161.0, 61.0), 1);
    assert!(anchor(&hit, 1), "{hit:?}");
    assert!(moves(&edit, 1), "a press nearer the anchor than its out handle end moves it: {edit:?}");
    // Midway between the anchor and its out handle end, at the same distance from both.
    let (hit, edit) = short_handle_press(far, p(162.0, 61.0), 1);
    assert!(anchor(&hit, 1), "{hit:?}");
    assert!(moves(&edit, 1), "a press as near the anchor as its out handle end moves it: {edit:?}");
    // Nearer the handle end.
    let (hit, edit) = short_handle_press(far, p(163.5, 60.0), 1);
    assert!(matches!(hit, Some(BezierHit::Handle { path: 1, knot, side: HandleSide::Out, .. }) if knot == kr(1)), "{hit:?}");
    assert!(
        matches!(edit, Some(PathEdit::MoveHandle { path: 1, knot, side: HandleSide::Out, .. }) if knot == kr(1)),
        "a press nearer the handle end drags it: {edit:?}"
    );

    // A handle end on an anchor is at the same distance from every point: the anchor takes the press, whether the handle
    // is the anchor's own or the next anchor's.
    for at in [p(260.0, 60.0), p(262.0, 61.0)] {
        let (hit, edit) = short_handle_press(far, at, 2);
        assert!(anchor(&hit, 2), "{hit:?}");
        assert!(moves(&edit, 2), "the anchor over its own handle end moves: {edit:?}");
    }
    let (hit, edit) = short_handle_press(p(160.0, 60.0), p(160.0, 60.0), 1);
    assert!(anchor(&hit, 1), "{hit:?}");
    assert!(moves(&edit, 1), "the anchor under the next anchor's in handle end moves: {edit:?}");
}

// The overlay declares its anchors after the handle ends, and Tab still lands on the first anchor in keyboard order
// when no anchor is selected, with handle ends shown, and selects it.
#[trial]
fn a_hidden_anchor_does_not_take_a_visible_handle_ends_press() {
    for at in [p(164.0, 60.0), p(165.0, 60.0)] {
        let shown = vec![Knot::corner(p(60.0, 60.0)), Knot::new(p(160.0, 60.0), p(160.0, 60.0), p(164.0, 60.0), false), Knot::corner(p(260.0, 60.0))];
        let hidden = vec![Knot::corner(at), Knot::corner(p(200.0, 220.0))];
        let mut h = harness(vec![EditPath::new(1, vec![EditSubpath::new(shown, false), EditSubpath::new(hidden, false)])]);
        h.update(|st| (st.handles, st.selection) = (HandlesShown::All, sel(1, &[(0, 1)]).shown(Some(vec![0]))));
        let screen = h.screen(at);
        let view = h.state.borrow().view.expect("shown");
        let hit = {
            let st = h.state.borrow();
            BezierOverlay::hit_test(&st.paths, &st.selection, HandlesShown::All, &view, screen, 6.0)
        };
        assert!(matches!(hit, Some(BezierHit::Handle { path: 1, knot, side: HandleSide::Out }) if knot == kr(1)), "{hit:?}");
        h.drag(screen, vec2(0.0, FAR));
        assert!(
            matches!(h.last_change(), Some(PathEdit::MoveHandle { path: 1, knot, side: HandleSide::Out, .. }) if knot == kr(1)),
            "{:?}",
            h.last_change()
        );
    }
}

#[trial]
fn tab_with_nothing_selected_lands_on_the_first_anchor_with_handles_shown() {
    let mut h = harness(vec![path_a()]);
    h.update(|st| st.handles = HandlesShown::All);
    h.fixture.key(egui::Key::Tab, egui::Modifiers::NONE).key(egui::Key::Tab, egui::Modifiers::NONE).settle();
    assert_eq!(h.state.borrow().selection, sel(1, &[(0, 0)]));
}

// A selected anchor in a hidden subpath takes no focus: Tab lands on the first anchor shown, not on the first handle
// end, and selects it.
#[trial]
fn tab_lands_on_the_first_anchor_shown_when_the_selected_one_is_hidden() {
    let hidden = [(60.0, 60.0), (160.0, 60.0)].map(|(x, y)| Knot::corner(p(x, y)));
    let shown = vec![Knot::new(p(60.0, 200.0), p(60.0, 200.0), p(100.0, 240.0), false), Knot::corner(p(160.0, 200.0))];
    let mut h = harness(vec![EditPath::new(1, vec![EditSubpath::new(hidden.to_vec(), false), EditSubpath::new(shown, false)])]);
    h.update(|st| (st.handles, st.selection) = (HandlesShown::All, sel(1, &[(0, 0)]).shown(Some(vec![1]))));
    h.fixture.key(egui::Key::Tab, egui::Modifiers::NONE).key(egui::Key::Tab, egui::Modifiers::NONE).settle();
    let st = h.state.borrow();
    assert_eq!((st.selection.path, st.selection.anchors.as_slice()), (Some(1), [KnotRef::new(1, 0)].as_slice()), "{:?}", st.selection);
}

/// The paint of `selection` over both paths, as text.
fn painted(selection: PathSelection) -> String {
    let mut h = two_paths();
    h.update(|st| st.selection = selection);
    format!("{:?}", h.fixture.frame_shapes())
}

// An anchor listed in `others` draws selected but is no part of the edit: no handle of it answers a hit, and a press
// on it edits only that anchor, never the edited path's selected knots.
#[trial]
fn anchors_of_other_paths_draw_selected_and_stay_out_of_the_edit() {
    let mut other = path_b();
    other.subpaths[0].knots[0] = Knot::smooth(p(60.0, 200.0), p(90.0, 170.0));
    let mut h = harness(vec![path_a(), other]);
    h.update(|st| st.selection = sel(1, &[(0, 1)]).also(2, vec![kr(0)]));
    let view = h.state.borrow().view.expect("shown");
    {
        let st = h.state.borrow();
        let at = h.screen(p(90.0, 170.0));
        let hit = BezierOverlay::hit_test(&st.paths, &st.selection, HandlesShown::Selected, &view, at, 6.0);
        assert!(!matches!(hit, Some(BezierHit::Handle { .. })), "{hit:?}");
    }
    let anchor = h.screen(p(60.0, 200.0));
    h.drag(anchor, vec2(0.0, FAR));
    let change = h.last_change();
    assert!(matches!(&change, Some(PathEdit::MoveAnchors { path: 2, anchors, .. }) if *anchors == vec![kr(0)]), "{change:?}");

    let listed = painted(sel(1, &[]).also(2, vec![kr(0)]));
    assert_eq!(listed, painted(sel(2, &[(0, 0)])), "a listed anchor fills as a selected one");
    assert_ne!(listed, painted(sel(1, &[])), "and differs from an unselected one");
}

// The handles of an anchor listed in `others` draw only where they reach the overlay: on it, or with a line across it
// from an anchor off it, they add vertices to the marks; wholly off it, they add none.
#[trial]
fn handles_of_other_paths_off_the_overlay_add_nothing_to_the_marks() {
    let vertices = |anchor: Point, out: Point, listed: bool| {
        let mut other = path_b();
        other.subpaths[0].knots[0] = Knot::smooth(anchor, out);
        let mut h = harness(vec![path_a(), other]);
        let selection = if listed { sel(1, &[(0, 1)]).also(2, vec![kr(0)]) } else { sel(1, &[(0, 1)]) };
        h.update(|st| st.selection = selection);
        let shapes = h.fixture.frame_shapes();
        shapes.iter().map(|shape| if let egui::Shape::Mesh(mesh) = shape { mesh.vertices.len() } else { 0 }).sum::<usize>()
    };
    let on = (p(60.0, 200.0), p(90.0, 170.0));
    assert!(vertices(on.0, on.1, true) > vertices(on.0, on.1, false), "on the overlay, the listed anchor's handles draw");
    let across = (p(-20_000.0, 200.0), p(20_000.0, 200.0));
    assert!(vertices(across.0, across.1, true) > vertices(across.0, across.1, false), "a line across the overlay draws");
    let off = (p(-20_000.0, 200.0), p(-19_970.0, 170.0));
    assert_eq!(vertices(off.0, off.1, true), vertices(off.0, off.1, false), "wholly off it, they add nothing");
}

// With sizes whose handle ends are wider than the reach of a press, the end of another path's handle that lies off the
// overlay, but within its own half side and stroke of it, still draws: its square paints into the overlay. With a
// fixed revision, handles widened after a pass draw too, as the shapes kept for the narrower ones are not reused.
#[trial]
fn a_wide_handle_end_of_another_path_just_off_the_overlay_draws() {
    let sizes = br#"{"all":{"size.handle.sm":32,"size.handle.md":32}}"#;
    let vertices = |listed: bool, revision: Option<u64>| {
        let mut other = path_b();
        other.subpaths[0].knots[0] = Knot::smooth(p(-60.0, 200.0), p(-10.0, 200.0));
        let mut h = harness(vec![path_a(), other]);
        let selection = if listed { sel(1, &[(0, 1)]).also(2, vec![kr(0)]) } else { sel(1, &[(0, 1)]) };
        h.update(|st| (st.selection, st.revision) = (selection, revision));
        h.fixture.frame_shapes();
        let mut root = craft_ui::runtime::env::RootEnv::default();
        root.sizes = std::sync::Arc::new(craft_theme::AppSizes::parse(sizes).expect("the sizes parse"));
        h.fixture.root(root);
        let shapes = h.fixture.frame_shapes();
        shapes.iter().map(|shape| if let egui::Shape::Mesh(mesh) = shape { mesh.vertices.len() } else { 0 }).sum::<usize>()
    };
    for revision in [None, Some(1)] {
        assert!(vertices(true, revision) > vertices(false, revision), "{revision:?}: the wide handle end 10 points off the overlay draws");
    }
}

// The edited path's own handles use the same draw reach (`handle_reach` and lines crossing the overlay) while keeping
// press hits strictly within `reach`.
#[trial]
fn a_wide_or_crossing_handle_of_the_edited_path_off_the_overlay_draws_without_taking_hits() {
    let sizes = br#"{"all":{"size.handle.sm":32,"size.handle.md":32}}"#;
    let wide_vertices = |selected: bool, revision: Option<u64>| {
        let mut edited = path_b();
        edited.subpaths[0].knots[0] = Knot::smooth(p(-60.0, 200.0), p(-10.0, 200.0));
        edited.subpaths[1].knots[0] = Knot::corner(p(-60.0, 240.0));
        let mut h = harness(vec![edited]);
        let selection = if selected { sel(2, &[(0, 0)]) } else { sel(2, &[(1, 0)]) };
        h.update(|st| (st.selection, st.revision) = (selection, revision));
        h.fixture.frame_shapes();
        let mut root = craft_ui::runtime::env::RootEnv::default();
        root.sizes = std::sync::Arc::new(craft_theme::AppSizes::parse(sizes).expect("the sizes parse"));
        h.fixture.root(root);
        let shapes = h.fixture.frame_shapes();
        let count = shapes.iter().map(|shape| if let egui::Shape::Mesh(mesh) = shape { mesh.vertices.len() } else { 0 }).sum::<usize>();
        if selected && revision.is_none() {
            let inside_painted_end = h.screen(p(1.0, 190.0));
            h.fixture.frame(vec![pointer::moved(inside_painted_end), pointer::press(inside_painted_end)]);
            assert!(h.state.borrow().pressed_empty, "a press inside the wide handle's painted circle but past `reach` misses the handle");
            assert!(h.state.borrow().changes.is_empty(), "the press starts no handle edit");
        }
        count
    };
    for revision in [None, Some(1)] {
        assert!(
            wide_vertices(true, revision) > wide_vertices(false, revision),
            "{revision:?}: the edited path's wide handle end 10 points off the overlay draws"
        );
    }

    let line_vertices = |anchor: Point, out: Point, selected: bool| {
        let mut edited = path_b();
        edited.subpaths[0].knots[0] = Knot::smooth(anchor, out);
        edited.subpaths[1].knots[0] = Knot::corner(p(-60.0, 240.0));
        let mut h = harness(vec![edited]);
        h.update(|st| st.selection = if selected { sel(2, &[(0, 0)]) } else { sel(2, &[(1, 0)]) });
        let shapes = h.fixture.frame_shapes();
        shapes.iter().map(|shape| if let egui::Shape::Mesh(mesh) = shape { mesh.vertices.len() } else { 0 }).sum::<usize>()
    };
    assert!(
        line_vertices(p(-20_000.0, 200.0), p(20_000.0, 200.0), true) > line_vertices(p(-20_000.0, 200.0), p(20_000.0, 200.0), false),
        "an edited path's handle line crossing the overlay with both ends off it draws"
    );
    assert_eq!(
        line_vertices(p(-20_000.0, 200.0), p(-19_970.0, 170.0), true),
        line_vertices(p(-20_000.0, 200.0), p(-19_970.0, 170.0), false),
        "an edited path's handle wholly off the overlay adds nothing"
    );
}

// Observe the other-path handle marks that survive culling, not the total mesh vertices: a selected anchor
// can add vertices even when its handle was culled. Keep the selected geometry the same in both sides of each case.
#[trial]
fn the_feathered_edge_of_another_paths_handle_end_just_off_the_overlay_draws() {
    use craft_draw::ui::pen::bezier::laid::take_other_marks;
    let sizes = br#"{"all":{"size.handle.sm":32,"size.handle.md":32}}"#;
    let marks = |out_x: f64, feather_px: f32, layer_scale: f32, revision: Option<u64>| {
        let mut other = path_b();
        other.subpaths[0].knots[0] = Knot::smooth(p(-60.0, 200.0), p(out_x, 200.0));
        let mut h = harness(vec![path_a(), other]);
        h.update(|st| (st.selection, st.revision) = (sel(1, &[(0, 1)]).also(2, vec![kr(0)]), revision));
        let mut root = craft_ui::runtime::env::RootEnv::default();
        root.sizes = std::sync::Arc::new(craft_theme::AppSizes::parse(sizes).expect("the sizes parse"));
        h.fixture.root(root);
        h.fixture.frame_shapes();
        h.fixture.ctx().tessellation_options_mut(|options| options.feathering_size_in_pixels = feather_px);
        if (layer_scale - 1.0).abs() > f32::EPSILON {
            h.fixture.ctx().set_transform_layer(egui::LayerId::background(), egui::emath::TSTransform::from_scaling(layer_scale));
        }
        take_other_marks();
        h.fixture.frame_shapes();
        take_other_marks().expect("the overlay painted")
    };
    for revision in [None, Some(1)] {
        assert_eq!(marks(-20.0, 1.0, 1.0, revision), 0, "{revision:?}: the ordinary feather cannot reach");
        assert_eq!(marks(-20.0, 8.0, 1.0, revision), 1, "{revision:?}: a wider feather reaches the overlay");
        assert_eq!(marks(-19.5, 1.0, 1.0, revision), 0, "{revision:?}: the ordinary scale cannot reach");
        assert_eq!(marks(-19.5, 1.0, 0.25, revision), 1, "{revision:?}: shrinking the layer increases feather reach in its points");
    }
}

// The Path Options' handle style shows: a solid handle end fills in the path's colour with no outline and a hollow one
// as an unselected anchor with one, so the two look different.
#[trial]
fn solid_and_hollow_handle_ends_look_different() {
    let painted_as = |style: HandleStyle| {
        let mut h = two_paths();
        h.update(|st| {
            st.options.handles = style;
            st.selection = sel(1, &[(0, 2)]);
        });
        format!("{:?}", h.fixture.frame_shapes())
    };
    assert_ne!(painted_as(HandleStyle::Solid), painted_as(HandleStyle::Hollow));
}

// One anchor selected over all paths shows its handles; one in each path is two, so none.
#[trial]
fn one_anchor_shows_handles_only_while_one_anchor_is_selected_over_all_paths() {
    let mut h = two_paths();
    h.update(|st| st.handles = HandlesShown::OneAnchor);
    let view = h.state.borrow().view.expect("shown");
    let handle = h.screen(p(290.0, 100.0));
    let test = |selection: PathSelection| {
        let st = h.state.borrow();
        BezierOverlay::hit_test(&st.paths, &selection, HandlesShown::OneAnchor, &view, handle, 6.0)
    };
    assert!(matches!(test(sel(1, &[(0, 2)])), Some(BezierHit::Handle { path: 1, .. })));
    let two = test(sel(1, &[(0, 2)]).also(2, vec![kr(0)]));
    assert!(!matches!(two, Some(BezierHit::Handle { .. })), "{two:?}");
    let none = test(PathSelection::default());
    assert!(!matches!(none, Some(BezierHit::Handle { .. })), "{none:?}");
}

// Under `OneAnchor` the handles of an anchor listed in `others` draw while it is the only selected anchor over all
// paths, as `Selected` draws them; with an anchor of a third path listed too, neither path's handles draw.
#[trial]
fn one_anchor_draws_other_paths_handles_only_while_one_anchor_is_selected_over_all_paths() {
    let painted_with = |selection: PathSelection, handles: HandlesShown| {
        let mut other = path_b();
        other.subpaths[0].knots[0] = Knot::smooth(p(60.0, 200.0), p(90.0, 170.0));
        let third =
            EditPath::new(3, vec![EditSubpath::new(vec![Knot::smooth(p(300.0, 220.0), p(330.0, 190.0)), Knot::corner(p(360.0, 260.0))], false)]);
        let mut h = harness(vec![path_a(), other, third]);
        h.update(|st| (st.selection, st.handles) = (selection, handles));
        format!("{:?}", h.fixture.frame_shapes())
    };
    let one = || sel(1, &[]).also(2, vec![kr(0)]);
    assert_eq!(painted_with(one(), HandlesShown::OneAnchor), painted_with(one(), HandlesShown::Selected));
    let two = || sel(1, &[]).also(2, vec![kr(0)]).also(3, vec![kr(0)]);
    assert_ne!(painted_with(two(), HandlesShown::OneAnchor), painted_with(two(), HandlesShown::Selected));
    assert_eq!(
        painted_with(two(), HandlesShown::OneAnchor),
        painted_with(sel(1, &[]).also(2, vec![kr(0)]).also(3, vec![kr(0)]), HandlesShown::OneAnchor),
        "painting is the same from frame to frame"
    );
}

// A frame reads the selection's anchor lists a number of times that grows with the selection, not with its square:
// doubling the selected anchors of the edited path and the number of other paths listed at most doubles the entries
// read (a search of the lists for each anchor laid out or drawn quadruples them).
#[trial]
fn a_frame_reads_the_selections_anchor_lists_in_proportion_to_the_selection() {
    let reads_for = |n: usize| {
        let knot = |i: usize| Knot::smooth(p(20.0 + (i % 40) as f64 * 12.0, 20.0 + (i / 40) as f64 * 12.0), p(26.0 + (i % 40) as f64 * 12.0, 20.0));
        let edited = EditPath::new(1, vec![EditSubpath::new((0..n).map(knot).collect(), false)]);
        let others: Vec<EditPath> =
            (0..n).map(|i| EditPath::new(2 + i as u64, vec![EditSubpath::new((0..4).map(|k| knot(i * 4 + k)).collect(), true)])).collect();
        let mut selection = PathSelection::new(Some(1), (0..n).map(kr).collect(), None);
        for other in &others {
            selection = selection.also(other.key, (0..4).map(kr).collect());
        }
        let mut h = harness(std::iter::once(edited).chain(others).collect());
        craft_draw::ui::pen::bezier::reads::take();
        h.update(|st| st.selection = selection);
        craft_draw::ui::pen::bezier::reads::take()
    };
    let (small, large) = (reads_for(60), reads_for(120));
    assert!(small > 0, "the frame reads the selection");
    assert!(large < small * 3, "{small} entries read for 60 selected paths, {large} for 120");
}

// A pass lays out the anchors, handles and segments once for all of its steps (parts, update, paint, access): a frame
// at rest lays out one scene per pass.
#[trial]
fn a_pass_lays_out_the_overlays_scene_once() {
    for tool in [BezierTool::Direct, BezierTool::Anchors] {
        let mut h = two_paths();
        h.update(|st| (st.tool, st.selection) = (tool, sel(1, &[(0, 1)])));
        craft_draw::ui::pen::bezier::laid::take();
        h.fixture.frame(Vec::new());
        let (laid, passes) = (craft_draw::ui::pen::bezier::laid::take(), h.fixture.passes());
        assert!(passes > 0, "{tool:?}: the frame ran");
        assert_eq!(laid, passes, "{tool:?}: {laid} scenes laid out in {passes} passes");
    }
}

// With a revision of the paths, a frame at rest under the same view and selection lays out no scene and flattens no
// subpath: the overlay draws what it kept. Without one, every frame flattens the outlines again.
#[trial]
fn a_revision_keeps_the_scene_and_the_outlines_from_frame_to_frame() {
    for tool in [BezierTool::Direct, BezierTool::Anchors] {
        let rest = |revision: Option<u64>| {
            let mut h = two_paths();
            h.update(|st| (st.tool, st.selection, st.revision) = (tool, sel(1, &[(0, 1)]), revision));
            craft_draw::ui::pen::bezier::laid::take();
            craft_draw::ui::pen::bezier::laid::take_flattened();
            h.fixture.frame(Vec::new());
            assert!(h.fixture.passes() > 0, "{tool:?}: the frame ran");
            (craft_draw::ui::pen::bezier::laid::take(), craft_draw::ui::pen::bezier::laid::take_flattened())
        };
        assert_eq!(rest(Some(1)), (0, 0), "{tool:?}: scenes laid out and subpaths flattened at rest with a revision");
        let (_, flattened) = rest(None);
        assert!(flattened > 0, "{tool:?}: without a revision the frame flattens the outlines");
    }
}

/// `n` closed squares of four smooth anchors in a grid.
fn squares(n: u64) -> Vec<EditPath> {
    (0..n)
        .map(|i| {
            let (x, y) = (20.0 + (i % 20) as f64 * 20.0, 20.0 + (i / 20) as f64 * 20.0);
            let knots =
                [(0.0, 0.0), (10.0, 0.0), (10.0, 10.0), (0.0, 10.0)].map(|(dx, dy)| Knot::smooth(p(x + dx, y + dy), p(x + dx + 3.0, y + dy + 1.0)));
            EditPath::new(i + 1, vec![EditSubpath::new(knots.to_vec(), true)])
        })
        .collect()
}

// The anchors and handles paint as one shape however many there are: a frame paints one shape more than the outlines
// alone, for 2 paths and for 60 with every anchor selected and its handles shown.
#[trial]
fn the_anchors_and_handles_paint_as_one_shape_however_many_there_are() {
    for n in [2, 60] {
        let shapes = |anchors: AnchorsShown| {
            let mut selection = PathSelection::new(Some(1), (0..4).map(kr).collect(), None);
            for key in 2..=n {
                selection = selection.also(key, (0..4).map(kr).collect());
            }
            let mut h = harness(squares(n));
            h.update(|st| (st.anchors, st.selection) = (anchors, selection));
            h.fixture.frame_shapes()
        };
        let (all, outlines) = (shapes(AnchorsShown::All), shapes(AnchorsShown::Hidden));
        assert_eq!(all.len(), outlines.len() + 1, "{n} paths: the anchors and handles are one more shape");
        assert!(all.iter().any(|shape| matches!(shape, egui::Shape::Mesh(mesh) if !mesh.is_empty())), "{n} paths: they paint as a mesh");
    }
}

// A frame at rest paints the anchors and handles the context kept and tessellates none again; a hovered anchor, a new
// selection and a moved anchor each tessellate them again and paint what a new overlay paints.
#[trial]
fn the_anchors_and_handles_are_tessellated_again_only_when_they_change() {
    use craft_ui::primitives::take_kept_mesh_builds;
    let mut h = two_paths();
    h.update(|st| (st.selection, st.revision) = (sel(1, &[(0, 2)]), Some(1)));
    let rest = format!("{:?}", h.fixture.frame_shapes());
    take_kept_mesh_builds(h.fixture.ctx());
    h.fixture.idle(3);
    assert_eq!(take_kept_mesh_builds(h.fixture.ctx()), 0, "frames at rest tessellate nothing");

    let anchor = h.screen(p(160.0, 60.0));
    h.move_to(anchor);
    let hovered = format!("{:?}", h.fixture.frame_shapes());
    assert!(take_kept_mesh_builds(h.fixture.ctx()) > 0, "the hovered anchor's look is tessellated");
    assert_ne!(hovered, rest, "the hovered anchor shows its hover look");
    h.move_to(h.screen(p(400.0, 300.0)));
    assert_eq!(format!("{:?}", h.fixture.frame_shapes()), rest, "the pointer away, the anchors paint as at rest");

    type Change = fn(&mut State);
    let changes: [(&str, Change); 2] = [
        ("another selected anchor", |st| st.selection = sel(1, &[(0, 1)])),
        ("a moved anchor", |st| {
            st.paths[0].subpaths[0].knots[2].anchor = p(250.0, 70.0);
            st.revision = st.revision.map(|revision| revision + 1);
        }),
    ];
    for (what, change) in changes {
        take_kept_mesh_builds(h.fixture.ctx());
        h.update(change);
        assert!(take_kept_mesh_builds(h.fixture.ctx()) > 0, "{what}: tessellated again");
        let fresh = {
            let mut fresh = harness(h.state.borrow().paths.clone());
            let selection = h.state.borrow().selection.clone();
            fresh.update(|st| st.selection = selection);
            format!("{:?}", fresh.fixture.frame_shapes())
        };
        assert_eq!(format!("{:?}", h.fixture.frame_shapes()), fresh, "{what}: paints what a new overlay paints");
    }
}

// A kept drawing follows what it was kept for: after the host changes a path and its revision, the selection, or the
// view, the overlay with a revision paints what the overlay without one paints.
#[trial]
fn a_kept_drawing_follows_the_revision_the_selection_and_the_view() {
    type Change = fn(&mut State);
    let changes: [(&str, Change); 3] = [
        ("a moved anchor under a new revision", |st| {
            st.paths[0].subpaths[0].knots[1] = Knot::corner(p(170.0, 90.0));
            st.revision = st.revision.map(|revision| revision + 1);
        }),
        ("another selected anchor", |st| st.selection = sel(1, &[(0, 2)])),
        ("a rotated view", |st| st.rotation = 30.0),
    ];
    for (what, change) in changes {
        let painted = |revision: Option<u64>| {
            let mut h = two_paths();
            h.update(|st| (st.selection, st.revision) = (sel(1, &[(0, 1)]), revision));
            h.update(change);
            format!("{:?}", h.fixture.frame_shapes())
        };
        assert_eq!(painted(Some(1)), painted(None), "after {what}");
    }
}

// A reset the binding makes before the overlay's own step changes the paths without an edit of the overlay's: with a
// revision too, that pass draws the outlines and anchors of the restored paths where the next frame draws them (the
// focused anchor's fill may differ between the two).
#[trial]
fn the_pass_of_a_reset_paints_the_restored_paths() {
    let geometry = |shapes: Vec<egui::Shape>| {
        let placed = shapes.into_iter().filter_map(|shape| match shape {
            egui::Shape::Path(path) => Some(format!("{:?}", path.points)),
            egui::Shape::Rect(rect) => Some(format!("{:?}", rect.rect)),
            egui::Shape::Mesh(mesh) => Some(format!("{:?}", mesh.vertices.iter().map(|vertex| vertex.pos).collect::<Vec<_>>())),
            _ => None,
        });
        placed.collect::<Vec<_>>()
    };
    for revision in [None, Some(1)] {
        let mut h = harness(vec![path_a(), path_b()]);
        h.update(|st| (st.reset, st.revision) = (Some(vec![path_b()]), revision));
        h.fixture.key(egui::Key::Tab, egui::Modifiers::NONE).key(egui::Key::Tab, egui::Modifiers::NONE).settle();
        let delete = egui::Event::Key { key: egui::Key::Delete, physical_key: None, pressed: true, repeat: false, modifiers: egui::Modifiers::NONE };
        let reset = geometry(h.fixture.frame_shapes_with(vec![delete]));
        assert_eq!(h.state.borrow().paths, vec![path_b()], "revision {revision:?}: Delete with nothing selected resets the paths");
        let rest = geometry(h.fixture.frame_shapes());
        assert_eq!(reset, rest, "revision {revision:?}: the reset's pass paints the restored paths");
    }
}

// A press draws from the paths it began on and its drag from the paths it proposes, not from the shapes kept for the
// revision: with a revision a drag paints, frame by frame, what it paints without one, still frames included.
#[trial]
fn a_drag_with_a_revision_paints_what_it_paints_without_one() {
    let frames = |revision: Option<u64>| {
        let mut h = two_paths();
        h.update(|st| (st.selection, st.revision) = (sel(1, &[(0, 1)]), revision));
        let from = h.screen(p(160.0, 60.0));
        h.press_at(from);
        let pressed = format!("{:?}", h.fixture.frame_shapes());
        h.move_to(from + vec2(FAR, FAR));
        let still = format!("{:?}", h.fixture.frame_shapes());
        h.release_at(from + vec2(FAR, FAR));
        let rest = format!("{:?}", h.fixture.frame_shapes());
        (pressed, still, rest)
    };
    let (with, without) = (frames(Some(1)), frames(None));
    assert_eq!(with.0, without.0, "the frame after the press");
    assert_eq!(with.1, without.1, "a still frame of the drag");
    assert_eq!(with.2, without.2, "the frame after the release");
}

// An overlay that only displays its paths borrows them: it paints what a bound overlay paints under Anchors, declares
// no part even when given another tool, and its frames at rest with a revision flatten nothing.
#[trial]
fn display_paints_the_paths_it_borrows_as_anchors_does() {
    let shown = |display: bool, tool: BezierTool| {
        let mut h = two_paths();
        h.update(|st| (st.display, st.tool, st.selection, st.revision) = (display, tool, sel(1, &[(0, 1)]), Some(4)));
        h
    };
    let painted = |mut h: Harness| format!("{:?}", h.fixture.frame_shapes());
    assert_eq!(painted(shown(true, BezierTool::Anchors)), painted(shown(false, BezierTool::Anchors)));
    let mut h = shown(true, BezierTool::Direct);
    let id = h.state.borrow().id;
    assert!(h.fixture.part_rect(id, PartKey::new("anchor").at(0)).is_none(), "the first anchor declares no part");
    craft_draw::ui::pen::bezier::laid::take_flattened();
    h.fixture.frame(Vec::new());
    assert_eq!(craft_draw::ui::pen::bezier::laid::take_flattened(), 0, "subpaths flattened at rest");
}

// A step that sees other paths than the one before it lays out its own scene: the pass of an arrow nudge paints the
// moved anchor where the next frame, at rest, paints it.
#[trial]
fn the_pass_of_an_edit_paints_the_edited_anchors() {
    // With a revision too: the pass's edit leaves the shapes kept for the revision before it.
    for revision in [None, Some(1)] {
        let mut h = two_paths();
        h.update(|st| (st.selection, st.revision) = (sel(1, &[(0, 1)]), revision));
        h.fixture.key(egui::Key::Tab, egui::Modifiers::NONE).key(egui::Key::Tab, egui::Modifiers::NONE).settle();
        let arrow =
            egui::Event::Key { key: egui::Key::ArrowRight, physical_key: None, pressed: true, repeat: false, modifiers: egui::Modifiers::NONE };
        let nudged = format!("{:?}", h.fixture.frame_shapes_with(vec![arrow]));
        assert!(matches!(h.last_change(), Some(PathEdit::MoveAnchors { path: 1, .. })), "{:?}", h.last_change());
        let rest = format!("{:?}", h.fixture.frame_shapes());
        assert_eq!(nudged, rest, "revision {revision:?}: the nudge's pass paints the anchors of the nudged paths");
    }
}

// Under Anchors the overlay draws the anchors without declaring them: no part of an anchor and no AccessKit object,
// where Direct Selection declares both. The anchors still draw.
#[trial]
fn anchors_draws_its_anchors_with_no_part_and_no_accesskit_object() {
    for (tool, declared) in [(BezierTool::Direct, true), (BezierTool::Anchors, false)] {
        let mut h = two_paths();
        h.update(|st| (st.tool, st.selection) = (tool, sel(1, &[(0, 1)])));
        let id = h.state.borrow().id;
        assert_eq!(h.fixture.part_rect(id, PartKey::new("anchor").at(0)).is_some(), declared, "{tool:?}: the first anchor's part");
        let objects = h.fixture.by_role(Role::GRAPHICS_OBJECT).len();
        assert_eq!(objects > 0, declared, "{tool:?}: {objects} AccessKit objects");
    }
    let shapes = |anchors: AnchorsShown| {
        let mut h = two_paths();
        h.update(|st| (st.tool, st.anchors, st.selection) = (BezierTool::Anchors, anchors, sel(1, &[(0, 1)])));
        h.fixture.frame_shapes().len()
    };
    assert!(shapes(AnchorsShown::All) > shapes(AnchorsShown::Hidden), "Anchors draws the anchors that outlines only leave out");
}

// Hovering a segment under Add reports the segment with its parameter, which the preview anchor stands at.

// `AnchorsShown::Hidden` draws outlines only: no anchor, no handle, no part, no AccessKit object.

// ---- the anchor tools and the Curvature tool ----

// Arrows and select all belong to Direct, Convert and Curvature; Add, Delete and Auto Add/Delete have none.

#[trial]
fn cmd_or_ctrl_with_page_down_on_a_focused_anchor_scrolls_the_canvas_and_picks_no_part() {
    let mut h = harness_with(vec![path_a(), path_b()], true);
    // The canvas, then the overlay; Home picks the first anchor of path 1.
    h.fixture
        .key(egui::Key::Tab, egui::Modifiers::NONE)
        .key(egui::Key::Tab, egui::Modifiers::NONE)
        .key(egui::Key::Home, egui::Modifiers::NONE)
        .settle();
    let picked = h.state.borrow().selection.clone();
    assert!(!picked.anchors.is_empty(), "Home picks an anchor");
    let before = h.state.borrow().view.expect("the canvas showed").center;
    h.fixture.key(egui::Key::PageDown, egui::Modifiers::COMMAND).settle();
    let after = h.state.borrow().view.expect("the canvas showed").center;
    assert!(after.x > before.x && after.y == before.y, "the overlay leaves Cmd/Ctrl+Page Down to the canvas: {before:?} -> {after:?}");
    assert_eq!(h.state.borrow().selection, picked, "the page key picks no part");
}

// The Pen's Auto Add/Delete on a segment: a press, a drag and a release are one gesture that inserts the anchor and
// moves it, with the new anchor selected. Add Anchor's click inserts it where the segment was pressed and moves
// nothing (its drag pulls out handles: `an_add_anchor_drag_pulls_out_the_new_anchors_handles`).
#[trial]
fn an_add_anchor_drag_inserts_and_moves_the_new_anchor_in_one_gesture() {
    let mut h = two_paths();
    h.update(|st| st.tool = BezierTool::AutoAddDelete);
    let on = h.screen(p(110.0, 60.0));
    h.drag(on, vec2(0.0, FAR));
    {
        let st = h.state.borrow();
        assert_eq!(st.seen.iter().filter(|s| **s == Seen::Begin).count(), 1, "{:?}", st.seen);
        assert_eq!(st.seen.first(), Some(&Seen::Begin));
        assert_eq!(st.seen.last(), Some(&Seen::Commit));
        assert!(!st.seen.contains(&Seen::Set), "{:?}", st.seen);
        let Some(PathEdit::InsertAnchor { path: 1, segment, by, .. }) = st.changes.last().cloned() else { panic!("{:?}", st.changes) };
        assert_eq!(segment, kr(0));
        assert!(by.y > 10.0 && by.x.abs() < 1e-6, "{by:?}");
        let knots = &st.paths[0].subpaths[0].knots;
        assert_eq!(knots.len(), 5);
        assert!((knots[1].anchor.y - (60.0 + by.y)).abs() < 1e-6, "the new anchor moved with the pointer: {:?}", knots[1].anchor);
        assert_eq!(st.selection, sel(1, &[(0, 1)]));
        assert!(st.inserts.is_empty(), "the Insert key's report is not used");
    }

    // A click inserts without moving.
    let mut h = two_paths();
    h.update(|st| st.tool = BezierTool::AddAnchor);
    let on = h.screen(p(110.0, 60.0));
    h.press_at(on);
    h.release_at(on);
    let st = h.state.borrow();
    assert!(matches!(st.changes.last(), Some(PathEdit::InsertAnchor { by, .. }) if *by == Vec2::ZERO), "{:?}", st.changes);
    assert_eq!(st.paths[0].subpaths[0].knots.len(), 5);
    assert_eq!(st.selection, sel(1, &[(0, 1)]));
}

// Add Anchor's drag from a segment inserts the anchor where the segment was pressed and pulls out its handles, as the
// reference application does (PhotoCraft #12707): the out handle follows the pointer and the in handle mirrors it, in
// one gesture, the new anchor selected and smooth; ⇧ turns the handle to the nearest 45°, an axis keeping the
// drag's offset along it and a diagonal the shorter offset; ⌥ pressed during the drag breaks the pair, so only the
// out handle follows from then on.
#[trial]
fn an_add_anchor_drag_pulls_out_the_new_anchors_handles() {
    let add_anchor = || {
        let mut h = two_paths();
        h.update(|st| st.tool = BezierTool::AddAnchor);
        h
    };
    let close = |a: Vec2, b: Vec2| (a - b).hypot() < 1e-6;
    let on = p(110.0, 60.0);

    let mut h = add_anchor();
    let at = h.screen(on);
    h.drag(at, vec2(0.0, 60.0));
    {
        let st = h.state.borrow();
        assert_eq!(st.seen.iter().filter(|s| **s == Seen::Begin).count(), 1, "{:?}", st.seen);
        assert_eq!((st.seen.first(), st.seen.last()), (Some(&Seen::Begin), Some(&Seen::Commit)), "{:?}", st.seen);
        assert!(
            matches!(st.changes.last(), Some(PathEdit::PullAnchor { path: 1, segment, in_ctrl: None, .. }) if *segment == kr(0)),
            "{:?}",
            st.changes
        );
        let knots = &st.paths[0].subpaths[0].knots;
        assert_eq!(knots.len(), 5);
        let k = knots[1];
        assert!(k.anchor.distance(on) < 1e-3, "the anchor stays where the segment was pressed: {k:?}");
        assert!(close(k.out_ctrl - k.anchor, Vec2::new(0.0, 60.0)) && close(k.in_ctrl - k.anchor, Vec2::new(0.0, -60.0)), "{k:?}");
        assert!(k.smooth);
        assert_eq!(st.selection, sel(1, &[(0, 1)]));
    }

    // ⇧: the measured drags.
    for (by, out) in [((30.0, 80.0), (0.0, 80.0)), ((70.0, 40.0), (40.0, 40.0)), ((-50.0, -60.0), (-50.0, -50.0)), ((60.0, -20.0), (60.0, 0.0))] {
        let mut h = add_anchor();
        let at = h.screen(on);
        h.fixture.hold(egui::Modifiers::SHIFT);
        h.drag(at, vec2(by.0, by.1));
        h.fixture.hold(egui::Modifiers::NONE);
        let st = h.state.borrow();
        let k = st.paths[0].subpaths[0].knots[1];
        let out = Vec2::new(out.0, out.1);
        assert!(close(k.out_ctrl - k.anchor, out) && close(k.in_ctrl - k.anchor, -out), "{by:?}: {k:?}");
    }

    // ⌥ during the drag: the in handle stays where the pair had it, the out handle follows on.
    let mut h = add_anchor();
    let at = h.screen(on);
    h.press_at(at);
    h.move_to(at + vec2(-30.0, 0.0));
    h.move_to(at + vec2(-60.0, 0.0));
    h.fixture.hold(egui::Modifiers::ALT);
    h.move_to(at + vec2(-60.0, 20.0));
    h.move_to(at + vec2(-60.0, 40.0));
    h.release_at(at + vec2(-60.0, 40.0));
    h.fixture.hold(egui::Modifiers::NONE);
    let st = h.state.borrow();
    let k = st.paths[0].subpaths[0].knots[1];
    assert!(close(k.out_ctrl - k.anchor, Vec2::new(-60.0, 40.0)) && close(k.in_ctrl - k.anchor, Vec2::new(60.0, 0.0)), "{k:?}");
    assert!(!k.smooth, "a broken pair is a corner");
    assert_eq!(st.seen.iter().filter(|s| **s == Seen::Begin).count(), 1, "{:?}", st.seen);
}

// Convert on a segment: a drag on a straight one bends it when nothing of the path is selected and moves the path when
// every anchor is, a partial selection and a curved segment do nothing; handles within the straightness tolerance of
// their anchors still make the segment straight.
#[trial]
fn convert_bends_a_straight_segment_and_moves_a_fully_selected_path() {
    let mut h = two_paths();
    h.update(|st| st.tool = BezierTool::Convert);
    let straight = h.screen(p(110.0, 60.0));
    h.drag(straight, vec2(0.0, FAR));
    assert!(matches!(h.last_change(), Some(PathEdit::BendSegment { path: 1, .. })), "{:?}", h.last_change());
    let moved = h.state.borrow().paths[0].subpaths[0].knots.iter().take(2).map(|k| k.anchor.y).collect::<Vec<_>>();
    assert!(moved.iter().all(|y| *y > 70.0), "both ends of a straight segment move: {moved:?}");

    // A curved segment stays untaken.
    let mut h = two_paths();
    h.update(|st| st.tool = BezierTool::Convert);
    let curved_at = h.state.borrow().paths[0].subpaths[0].segment(1).expect("segment").eval(0.5);
    let curved = h.screen(curved_at);
    let before = h.state.borrow().paths.clone();
    h.drag(curved, vec2(0.0, FAR));
    assert!(h.state.borrow().changes.is_empty(), "{:?}", h.last_change());
    assert_eq!(h.state.borrow().paths, before);

    // A part of the path selected: nothing; every anchor selected: the whole path moves.
    let mut h = two_paths();
    let straight = h.screen(p(110.0, 60.0));
    h.update(|st| (st.tool, st.selection) = (BezierTool::Convert, sel(1, &[(0, 0)])));
    h.drag(straight, vec2(0.0, FAR));
    assert!(h.state.borrow().changes.is_empty(), "{:?}", h.last_change());
    h.update(|st| st.selection = sel(1, &[(0, 0), (0, 1), (0, 2), (0, 3)]));
    h.drag(straight, vec2(0.0, FAR));
    assert!(matches!(h.last_change(), Some(PathEdit::MoveAnchors { path: 1, anchors, .. }) if anchors.len() == 4), "{:?}", h.last_change());

    // Handles a hair off their anchors: the segment is straight all the same.
    let mut h = two_paths();
    h.update(|st| {
        st.tool = BezierTool::Convert;
        let knots = &mut st.paths[0].subpaths[0].knots;
        knots[0].out_ctrl.x += 1e-12;
        knots[1].in_ctrl.x -= 1e-12;
    });
    h.drag(straight, vec2(0.0, FAR));
    assert!(matches!(h.last_change(), Some(PathEdit::BendSegment { path: 1, .. })), "{:?}", h.last_change());
}

// Convert Point with ⌥ on a segment (PhotoCraft #12742), here a curved one of an open subpath, which a plain press leaves
// alone: a click selects the subpath and shows only its anchors, a drag moves a copy of it, also when ⌥ is let go during
// the drag, and the copy ends selected and shown. ⌥⇧, a path that takes no copies and a host that does not turn it on
// (the Pen's ⌥) change nothing.
#[trial]
fn alt_under_convert_selects_or_copies_the_subpath_of_a_segment() {
    let alt = egui::Modifiers::ALT;
    let convert = |path: EditPath, on: bool| {
        let mut h = harness(vec![path]);
        h.update(|st| (st.tool, st.alt_takes_subpath) = (BezierTool::Convert, on));
        let at = h.screen(path_a().subpaths[0].segment(1).expect("segment").eval(0.5));
        (h, at)
    };
    let whole = |subpath: usize| sel(1, &[0, 1, 2, 3].map(|knot| (subpath, knot))).shown(Some(vec![subpath]));

    // ⌥ and the button go down in one frame.
    let (mut h, at) = convert(path_a(), true);
    h.move_to(at);
    h.fixture.hold(alt);
    h.fixture.frame_held(vec![pointer::press(at)]);
    h.release_at(at);
    {
        let st = h.state.borrow();
        assert_eq!(st.selection, whole(0));
        assert!(st.changes.is_empty() && st.seen.is_empty() && !st.pressed_empty, "{:?} {:?}", st.changes, st.seen);
    }

    // The subpath is selected now: ⌥ copies it all the same.
    h.press_at(at);
    h.move_to(at + vec2(0.0, 25.0));
    h.fixture.hold(egui::Modifiers::NONE);
    h.move_to(at + vec2(0.0, 50.0));
    h.release_at(at + vec2(0.0, 50.0));
    {
        let st = h.state.borrow();
        let subs = &st.paths[0].subpaths;
        assert_eq!((subs.len(), &subs[0]), (2, &path_a().subpaths[0]), "the source stays");
        assert!(subs[1].knots.iter().zip(&subs[0].knots).all(|(copy, source)| near(copy.anchor, source.anchor + Vec2::new(0.0, 50.0))));
        assert_eq!(st.selection, whole(1));
        assert_eq!((st.seen.first(), st.seen.last()), (Some(&Seen::Begin), Some(&Seen::Commit)), "{:?}", st.seen);
    }

    for (path, on, mods) in [(path_a(), true, alt | egui::Modifiers::SHIFT), (path_a().copies(false), true, alt), (path_a(), false, alt)] {
        let (mut h, curved) = convert(path, on);
        let straight = h.screen(p(110.0, 60.0));
        for at in [curved, straight] {
            h.fixture.hold(mods);
            h.drag(at, vec2(0.0, 50.0));
            let st = h.state.borrow();
            assert!(st.changes.is_empty() && st.selection == PathSelection::default(), "on {on}, {mods:?}: {:?}", st.changes);
        }
    }
}

/// PhotoCraft's Convert Point reach (storytold/photocraft#12748, #13174): an anchor 5 device pixels from the press is
/// converted and one 6 px away is not, on every display scale. Without `anchor_reach_px` the theme's reach in points
/// applies; Direct Selection and the shown handles keep it either way.
#[trial]
fn a_convert_anchor_reach_in_device_pixels_holds_on_every_display_scale() {
    let anchor = p(60.0, 60.0);
    let converts = |ppp: f32, px: f32, reach: Option<f32>| {
        let mut h = two_paths();
        h.fixture.pixels_per_point(ppp);
        h.update(|st| (st.tool, st.anchor_reach_px) = (BezierTool::Convert, reach));
        let at = h.screen(anchor) - vec2(px / ppp, 0.0);
        h.drag(at, vec2(0.0, FAR));
        let st = h.state.borrow();
        match st.changes.last() {
            Some(PathEdit::Convert { path: 1, knot, out: Some(_), .. }) if *knot == kr(0) => true,
            None => false,
            other => panic!("{px} px at display scale {ppp}: {other:?}"),
        }
    };
    for ppp in [0.5, 0.75, 1.0, 1.25, 1.5, 2.0] {
        assert!(converts(ppp, 5.0, Some(5.01)), "5 px at display scale {ppp}");
        assert!(!converts(ppp, 6.0, Some(5.01)), "6 px at display scale {ppp}");
    }
    // The theme's reach is in points: 6 px at display scale 2 is 3 points, well inside it.
    assert!(converts(2.0, 6.0, None), "without a pixel reach");

    // Direct Selection keeps the theme's reach: 6 px at display scale 2 picks the anchor.
    let mut h = two_paths();
    h.fixture.pixels_per_point(2.0);
    h.update(|st| (st.tool, st.anchor_reach_px) = (BezierTool::Direct, Some(5.01)));
    let at = h.screen(anchor) - vec2(3.0, 0.0);
    h.press_at(at);
    h.release_at(at);
    assert!(h.state.borrow().selection.has_anchor(1, kr(0)), "Direct Selection picks the anchor 6 px away");

    // A shown handle keeps the theme's reach under Convert: 12 px (6 points) from it at display scale 2 drags it.
    let mut h = two_paths();
    h.fixture.pixels_per_point(2.0);
    h.update(|st| (st.tool, st.anchor_reach_px, st.selection) = (BezierTool::Convert, Some(5.01), sel(1, &[(0, 2)])));
    let at = h.screen(p(290.0, 100.0)) + vec2(6.0, 0.0);
    h.drag(at, vec2(0.0, FAR));
    assert!(matches!(h.last_change(), Some(PathEdit::MoveHandle { path: 1, side: HandleSide::Out, .. })), "{:?}", h.last_change());
}

/// With a revision the overlay keeps its parts from pass to pass; the Convert reach in device pixels is part of what
/// they were kept for, so after the display scale changes the anchors' parts cover the new reach.
#[trial]
fn a_kept_convert_reach_follows_the_display_scale() {
    let anchor = p(60.0, 60.0);
    let mut h = two_paths();
    h.update(|st| (st.tool, st.anchor_reach_px, st.revision) = (BezierTool::Convert, Some(5.01), Some(1)));
    // At display scale 0.5, 5 px are 10 points, past the theme's reach the parts were kept with at display scale 1.
    h.fixture.pixels_per_point(0.5);
    h.fixture.settle();
    let at = h.screen(anchor) - vec2(5.0 / 0.5, 0.0);
    h.drag(at, vec2(0.0, FAR));
    assert!(
        matches!(h.last_change(), Some(PathEdit::Convert { path: 1, knot, out: Some(_), .. }) if knot == kr(0)),
        "5 px at display scale 0.5 after a pass at 1: {:?}",
        h.last_change()
    );
}

// Delete reports the selected anchors with `segments` true under the tools that delete anchors; under Anchors and Auto
// Add/Delete it stays with the pen draft. A Delete Anchor click reports one anchor with `segments` false.
#[trial]
fn delete_keys_report_segments_and_only_deleting_tools_take_them() {
    for (tool, takes) in [(BezierTool::Direct, true), (BezierTool::AutoAddDelete, false), (BezierTool::Anchors, false)] {
        let mut h = two_paths();
        h.update(|st| (st.tool, st.selection) = (tool, sel(1, &[(0, 1)])));
        h.fixture.key(egui::Key::Tab, egui::Modifiers::NONE).key(egui::Key::Tab, egui::Modifiers::NONE);
        h.fixture.key(egui::Key::Delete, egui::Modifiers::NONE).settle();
        let st = h.state.borrow();
        if takes {
            assert_eq!(st.deletes, [AnchorDelete::new(1, vec![kr(1)], true)], "{tool:?}");
        } else {
            assert!(st.deletes.is_empty(), "{tool:?} leaves Delete to the pen draft: {:?}", st.deletes);
        }
    }

    let mut h = two_paths();
    h.update(|st| st.tool = BezierTool::DeleteAnchor);
    let anchor = h.screen(p(160.0, 60.0));
    h.press_at(anchor);
    h.release_at(anchor);
    assert_eq!(h.state.borrow().deletes, [AnchorDelete::new(1, vec![kr(1)], false)]);
}

// Delete Anchor on a segment: a drag bends it as Direct does and deletes nothing.
#[trial]
fn a_delete_anchor_drag_on_a_segment_bends_it() {
    let mut h = two_paths();
    h.update(|st| st.tool = BezierTool::DeleteAnchor);
    let segment = h.screen(p(110.0, 60.0));
    h.drag(segment, vec2(0.0, FAR));
    let st = h.state.borrow();
    assert!(matches!(st.changes.last(), Some(PathEdit::BendSegment { path: 1, .. })), "{:?}", st.changes);
    assert!(st.deletes.is_empty(), "{:?}", st.deletes);
}

// ⌥ with Delete Anchor on an anchor: a click picks the anchor's whole subpath and edits nothing; a drag
// moves a copy of it, which ends up selected, the source staying (PhotoCraft #33470); with ⇧ held too a drag does nothing.
#[trial]
fn alt_under_delete_anchor_picks_the_subpath_on_a_click_and_copies_it_on_a_drag() {
    let mut h = two_paths();
    h.update(|st| st.tool = BezierTool::DeleteAnchor);
    let anchor = h.screen(p(160.0, 60.0));
    h.fixture.hold(egui::Modifiers::ALT);
    h.press_at(anchor);
    h.release_at(anchor);
    {
        let st = h.state.borrow();
        assert_eq!(st.selection, sel(1, &[(0, 0), (0, 1), (0, 2), (0, 3)]));
        assert!(st.deletes.is_empty() && st.changes.is_empty() && st.seen.is_empty(), "{:?} {:?} {:?}", st.deletes, st.changes, st.seen);
    }

    h.update(|st| st.selection = PathSelection::default());
    h.fixture.hold(egui::Modifiers { alt: true, shift: true, ..egui::Modifiers::NONE });
    h.drag(anchor, vec2(FAR, FAR));
    {
        let st = h.state.borrow();
        assert_eq!(st.selection, PathSelection::default());
        assert!(st.deletes.is_empty() && st.changes.is_empty() && st.seen.is_empty());
    }

    // Escape during the drag: no copy, so none is selected.
    h.fixture.hold(egui::Modifiers::ALT);
    h.press_at(anchor);
    h.move_to(anchor + vec2(0.0, 25.0));
    h.move_to(anchor + vec2(0.0, 50.0));
    h.fixture.key(egui::Key::Escape, egui::Modifiers::ALT).settle();
    h.release_at(anchor + vec2(0.0, 50.0));
    {
        let st = h.state.borrow();
        assert_eq!((&st.selection, &st.paths[0]), (&PathSelection::default(), &path_a()));
    }

    h.drag(anchor, vec2(0.0, 50.0));
    let st = h.state.borrow();
    assert!(
        matches!(st.changes.last(), Some(PathEdit::DuplicateSubpath { path: 1, subpath: 0, by, grabbed: Some(knot), .. }) if *knot == kr(1) && near(Point::ZERO + *by, p(0.0, 50.0))),
        "{:?}",
        st.changes
    );
    let subs = &st.paths[0].subpaths;
    assert_eq!((subs.len(), &subs[0]), (2, &path_a().subpaths[0]), "the source stays");
    assert!(near(subs[1].knots[1].anchor, p(160.0, 110.0)), "the copy moved: {:?}", subs[1]);
    assert_eq!(st.selection, sel(1, &[(1, 0), (1, 1), (1, 2), (1, 3)]), "the copy is selected");
    assert!(st.deletes.is_empty(), "{:?}", st.deletes);
}

#[trial]
fn insert_on_a_picked_anchor_adds_one_halfway_along_the_segment_leaving_it() {
    let mut h = two_paths();
    // The canvas, then the overlay; Home picks the first anchor of path 1.
    h.fixture.key(egui::Key::Tab, egui::Modifiers::NONE).key(egui::Key::Tab, egui::Modifiers::NONE).key(egui::Key::Home, egui::Modifiers::NONE);
    h.fixture.key(egui::Key::Insert, egui::Modifiers::NONE).settle();
    assert_eq!(h.state.borrow().inserts, [(1, kr(0), 0.5)]);
    // End picks the last anchor of path 2's open line: no segment leaves it.
    h.fixture.key(egui::Key::End, egui::Modifiers::NONE).key(egui::Key::Insert, egui::Modifiers::NONE).settle();
    assert_eq!(h.state.borrow().inserts.len(), 1, "nothing to insert after the last anchor of an open subpath");
}

// ⇧ during an anchor drag: a 5:12 move stays on the horizontal, also with the f32 noise of the screen mapping, a 12:5
// one on the vertical, a 45° move goes on the diagonal; the drag proposes what it commits (#13684).
#[trial]
fn shift_keeps_an_anchor_drag_on_the_axis_or_the_diagonal() {
    let cases =
        [((60.0, -25.0), p(220.0, 60.0)), ((60.0, -25.00005), p(220.0, 60.0)), ((25.0, 60.0), p(160.0, 120.0)), ((50.0, -50.0), p(210.0, 10.0))];
    for ((dx, dy), want) in cases {
        let mut h = two_paths();
        let anchor = h.screen(p(160.0, 60.0));
        let to = anchor + vec2(dx, dy);
        h.press_at(anchor);
        // ⇧ at the press would add the anchor to the selection: it comes once the drag is under way.
        h.move_to(anchor + vec2(dx, dy) * 0.5);
        h.fixture.hold(egui::Modifiers::SHIFT);
        h.move_to(to);
        let Some(PathEdit::MoveAnchors { by, .. }) = h.last_change() else { panic!("an anchor move: {:?}", h.last_change()) };
        let proposed = p(160.0, 60.0) + by;
        h.release_at(to);
        h.fixture.hold(egui::Modifiers::NONE);
        let st = h.state.borrow();
        let committed = st.paths[0].subpaths[0].knots[1].anchor;
        assert!(proposed.distance(want) < 1e-3, "({dx}, {dy}) proposes {proposed:?}, wants {want:?}");
        assert!(committed.distance(proposed) < 1e-9, "({dx}, {dy}) commits {committed:?}, proposed {proposed:?}");
        assert_eq!(st.seen.last(), Some(&Seen::Commit));
    }
}

// ⇧ pressed during a segment drag, under every tool that drags one: a move within the axis band stays on that
// axis, one past it takes the shorter offset on both axes (measured, storytold/photocraft#33465).
#[trial]
fn shift_keeps_a_segment_drag_on_the_axis_or_the_diagonal() {
    let cases = [((30.0, 15.0), Vec2::new(30.0, 0.0)), ((10.0, 40.0), Vec2::new(0.0, 40.0)), ((30.0, 28.0), Vec2::new(28.0, 28.0))];
    for tool in [BezierTool::DeleteAnchor, BezierTool::Direct, BezierTool::Convert] {
        for ((dx, dy), want) in cases {
            let mut h = two_paths();
            h.update(|st| st.tool = tool);
            let segment = h.screen(p(110.0, 60.0));
            // Convert takes no segment press with ⇧ down: it comes once the drag is under way.
            h.press_at(segment);
            h.move_to(segment + vec2(dx, dy) * 0.5);
            h.fixture.hold(egui::Modifiers::SHIFT);
            h.move_to(segment + vec2(dx, dy));
            h.release_at(segment + vec2(dx, dy));
            h.fixture.hold(egui::Modifiers::NONE);
            let Some(PathEdit::BendSegment { by, .. }) = h.last_change() else { panic!("{tool:?}: a segment move: {:?}", h.last_change()) };
            assert!((by - want).hypot() < 1e-3, "{tool:?} ({dx}, {dy}) moves {by:?}, wants {want:?}");
        }
    }
}

// ⇧ during a handle drag turns the handle to the nearest 45° about its anchor, also when pressed mid-drag: about 20°
// lands on the axis, about 40° on the diagonal, and photocraft#15760's measured (-78, +140) on (-78, +78); without ⇧
// the handle follows the pointer.
#[trial]
fn shift_locks_a_handle_drag_to_the_nearest_45_degrees() {
    let anchor = p(260.0, 60.0);
    let cases =
        [(p(360.0, 96.0), p(360.0, 60.0)), (p(340.0, 127.0), p(327.0, 127.0)), (anchor + Vec2::new(-78.0, 140.0), anchor + Vec2::new(-78.0, 78.0))];
    for (shift, (target, locked)) in cases.iter().flat_map(|c| [(true, *c), (false, *c)]) {
        let mut h = two_paths();
        h.update(|st| st.selection = sel(1, &[(0, 2)]));
        let handle = h.screen(p(290.0, 100.0));
        let to = h.screen(target);
        h.press_at(handle);
        h.move_to(handle + (to - handle) * 0.5);
        if shift {
            h.fixture.hold(egui::Modifiers::SHIFT);
        }
        h.move_to(to);
        let Some(PathEdit::MoveHandle { to: got, .. }) = h.last_change() else { panic!("a handle move: {:?}", h.last_change()) };
        h.release_at(to);
        h.fixture.hold(egui::Modifiers::NONE);
        let want = if shift { locked } else { target };
        assert!(got.distance(want) < 1e-3, "shift {shift}: {target:?} gives {got:?}, wants {want:?}");
    }
}

// Delete Anchor with only some subpaths' anchors shown (#12769): a click on a hidden anchor deletes nothing and
// edits nothing, selects that anchor and shows only its subpath; the next click on it deletes it.
#[trial]
fn a_delete_anchor_click_on_a_hidden_anchor_shows_its_subpath_and_deletes_nothing() {
    let mut h = harness(vec![path_b()]);
    h.update(|st| (st.tool, st.selection) = (BezierTool::DeleteAnchor, PathSelection::new(Some(2), Vec::new(), None).shown(Some(vec![0]))));
    let hidden = h.screen(p(200.0, 220.0));
    h.press_at(hidden);
    h.release_at(hidden);
    {
        let st = h.state.borrow();
        assert!(st.deletes.is_empty() && st.changes.is_empty() && st.seen.is_empty(), "{:?} {:?} {:?}", st.deletes, st.changes, st.seen);
        assert_eq!(st.selection, sel(2, &[(1, 0)]).shown(Some(vec![1])));
    }
    h.press_at(hidden);
    h.release_at(hidden);
    assert_eq!(h.state.borrow().deletes, [AnchorDelete::new(2, vec![KnotRef::new(1, 0)], false)]);
}

// The keyboard reaches only the anchors shown: with the square hidden, Home picks the line's first anchor, and the
// selection keeps showing only the line.
#[trial]
fn hidden_anchors_take_no_keyboard_stop() {
    let mut h = harness(vec![path_b()]);
    h.update(|st| st.selection = PathSelection::new(Some(2), Vec::new(), None).shown(Some(vec![1])));
    h.fixture
        .key(egui::Key::Tab, egui::Modifiers::NONE)
        .key(egui::Key::Tab, egui::Modifiers::NONE)
        .key(egui::Key::Home, egui::Modifiers::NONE)
        .settle();
    assert_eq!(h.state.borrow().selection, sel(2, &[(1, 0)]).shown(Some(vec![1])));
}

// After the host deleted an anchor of a Delete Anchor click: the anchor that followed is selected with only its
// subpath shown, the first of a closed subpath after its last, none after an open subpath's last; when the delete
// removed a subpath nothing is selected and every subpath shows.
#[trial]
fn after_a_delete_the_following_anchor_is_selected_and_its_subpath_shown() {
    let deleted = |subpath: usize, knot: usize| {
        let mut path = path_b();
        assert!(path.subpaths[subpath].remove_knot(knot));
        PathSelection::after_delete(&path, KnotRef::new(subpath, knot), 2)
    };
    assert_eq!(deleted(0, 1), sel(2, &[(0, 1)]).shown(Some(vec![0])));
    assert_eq!(deleted(0, 3), sel(2, &[(0, 0)]).shown(Some(vec![0])), "a closed subpath wraps to its first anchor");
    assert_eq!(deleted(1, 1), sel(2, &[]).shown(Some(vec![1])), "nothing follows an open subpath's last anchor");
    let mut path = path_b();
    path.subpaths.remove(1);
    assert_eq!(PathSelection::after_delete(&path, KnotRef::new(1, 0), 2), sel(2, &[]));
}

// Direct Selection's ⌥ drag on a segment drags a copy of its subpath (#13756): the copy goes last, moved by the drag,
// the source stays, and the copy ends selected, its anchors shown beside those already shown. ⇧ during the drag takes
// the anchor ⇧ rule. A ⌥ click selects the subpath and edits nothing; on a path that takes no copies the drag moves
// the subpath.
#[trial]
fn an_alt_drag_on_a_segment_drags_a_copy_of_its_subpath() {
    let on_square = |h: &Harness| h.screen(p(100.0, 200.0));
    let square = || path_b().subpaths[0].clone();

    let mut h = harness(vec![path_b()]);
    h.update(|st| st.selection = PathSelection::new(Some(2), Vec::new(), None).shown(Some(vec![1])));
    let on = on_square(&h);
    h.fixture.hold(egui::Modifiers::ALT);
    h.drag(on, vec2(0.0, 80.0));
    h.fixture.hold(egui::Modifiers::NONE);
    {
        let st = h.state.borrow();
        assert!(matches!(st.changes.last(), Some(PathEdit::DuplicateSubpath { path: 2, subpath: 0, .. })), "{:?}", st.changes);
        let subpaths = &st.paths[0].subpaths;
        assert_eq!(subpaths.len(), 3);
        assert_eq!(subpaths[..2], path_b().subpaths[..], "the source stays");
        let moved =
            subpaths[2].knots.iter().zip(&square().knots).all(|(copy, source)| copy.anchor.distance(source.anchor + Vec2::new(0.0, 80.0)) < 1e-3);
        assert!(moved && subpaths[2].closed, "{:?}", subpaths[2]);
        assert_eq!(st.selection, sel(2, &[(2, 0), (2, 1), (2, 2), (2, 3)]).shown(Some(vec![1, 0, 2])));
        assert_eq!((st.seen.first(), st.seen.last()), (Some(&Seen::Begin), Some(&Seen::Commit)), "{:?}", st.seen);
    }

    // ⇧ once the drag is under way: a 5:12 move stays on the horizontal.
    let mut h = harness(vec![path_b()]);
    let on = on_square(&h);
    h.fixture.hold(egui::Modifiers::ALT);
    h.press_at(on);
    h.move_to(on + vec2(30.0, -12.5));
    h.fixture.hold(egui::Modifiers::ALT | egui::Modifiers::SHIFT);
    h.move_to(on + vec2(60.0, -25.0));
    h.release_at(on + vec2(60.0, -25.0));
    h.fixture.hold(egui::Modifiers::NONE);
    let first = h.state.borrow().paths[0].subpaths[2].knots[0].anchor;
    assert!(first.distance(p(120.0, 200.0)) < 1e-3, "{first:?}");

    // A ⌥ click selects the subpath.
    let mut h = harness(vec![path_b()]);
    let on = on_square(&h);
    h.fixture.hold(egui::Modifiers::ALT);
    h.press_at(on);
    h.release_at(on);
    h.fixture.hold(egui::Modifiers::NONE);
    {
        let st = h.state.borrow();
        assert_eq!(st.selection, sel(2, &[(0, 0), (0, 1), (0, 2), (0, 3)]));
        assert!(st.changes.is_empty() && st.seen.is_empty(), "{:?} {:?}", st.changes, st.seen);
        assert_eq!(st.paths, [path_b()]);
    }

    // A path that takes no copies: the subpath moves.
    let mut h = harness(vec![path_b().copies(false)]);
    let on = on_square(&h);
    h.fixture.hold(egui::Modifiers::ALT);
    h.drag(on, vec2(0.0, 80.0));
    h.fixture.hold(egui::Modifiers::NONE);
    let st = h.state.borrow();
    assert!(matches!(st.changes.last(), Some(PathEdit::MoveAnchors { path: 2, anchors, .. }) if anchors.len() == 4), "{:?}", st.changes);
    assert_eq!(st.paths[0].subpaths.len(), 2);
}

// Add Anchor's cursor says what a click does (#13292): the pen with "+" over a segment a click splits, the arrow over
// an anchor; under ⌘ the cursor is the host tool's; the canvas's precise cursor makes it the crosshair.
#[trial]
fn add_anchor_shows_the_pen_with_plus_over_a_segment_and_the_arrow_over_an_anchor() {
    use craft_behavior::{Cursor, CursorBadge, PaintedCursor};
    let cursor_at = |h: &mut Harness, at: Point, mods: egui::Modifiers| {
        let at = h.screen(at);
        h.fixture.hold(mods);
        h.fixture.frame(vec![pointer::moved(at)]);
        h.fixture.frame(Vec::new());
        h.fixture.hold(egui::Modifiers::NONE);
        craft_ui::runtime::cursor::current(h.fixture.ctx())
    };
    let pen_plus = |cursor: &Option<Cursor>| matches!(cursor, Some(Cursor::Painted(PaintedCursor::Tool { badge: Some(CursorBadge::Add), .. })));
    let (segment, anchor) = (p(110.0, 60.0), p(160.0, 60.0));

    let mut h = two_paths();
    h.update(|st| st.tool = BezierTool::AddAnchor);
    let over_segment = cursor_at(&mut h, segment, egui::Modifiers::NONE);
    assert!(pen_plus(&over_segment), "{over_segment:?}");
    assert_eq!(cursor_at(&mut h, anchor, egui::Modifiers::NONE), Some(Cursor::Painted(PaintedCursor::arrow(false))));
    let with_cmd = cursor_at(&mut h, segment, egui::Modifiers::COMMAND);
    assert!(!pen_plus(&with_cmd), "{with_cmd:?}");

    h.update(|st| st.precise = true);
    for at in [segment, anchor] {
        assert_eq!(cursor_at(&mut h, at, egui::Modifiers::NONE), Some(Cursor::Painted(PaintedCursor::Crosshair)), "{at:?}");
    }
}

// Add Anchor with ⌥ takes the whole subpath, as the reference application does (PhotoCraft #12709), instead of
// turning into Delete Anchor: a click on a segment selects every anchor of its subpath and adds nothing; a drag moves
// a copy of the subpath, which ends up selected, the source staying; a drag from an anchor
// copies it too (PhotoCraft #33085), a click on one deletes and selects nothing; there is no hover mark and the cursor
// is the arrow with "+" over the parts. Delete Anchor with ⌥ still adds.
#[trial]
fn alt_under_add_anchor_selects_or_copies_the_whole_subpath() {
    use craft_behavior::{Cursor, CursorBadge, PaintedCursor};
    let add_anchor = || {
        let mut h = two_paths();
        h.update(|st| st.tool = BezierTool::AddAnchor);
        h.fixture.hold(egui::Modifiers::ALT);
        h
    };
    let click = |h: &mut Harness, at: Pos2| {
        h.press_at(at);
        h.release_at(at);
    };
    let segment = p(110.0, 60.0);

    let mut h = add_anchor();
    let at = h.screen(segment);
    h.move_to(at);
    h.fixture.frame(Vec::new());
    let arrow_plus = Some(Cursor::Painted(PaintedCursor::badged(craft_behavior::CursorIcon::Default, CursorBadge::Add)));
    assert_eq!(craft_ui::runtime::cursor::current(h.fixture.ctx()), arrow_plus);
    assert_eq!(h.state.borrow().hover.map(|hit| hit.path()), Some(1));
    click(&mut h, at);
    {
        let st = h.state.borrow();
        assert_eq!(st.selection, sel(1, &[(0, 0), (0, 1), (0, 2), (0, 3)]));
        assert!(st.changes.is_empty() && st.seen.is_empty() && st.deletes.is_empty(), "{:?} {:?} {:?}", st.changes, st.seen, st.deletes);
        assert_eq!(st.paths, [path_a(), path_b()]);
    }

    let mut h = add_anchor();
    let at = h.screen(segment);
    h.drag(at, vec2(0.0, 50.0));
    {
        let st = h.state.borrow();
        assert!(matches!(st.changes.last(), Some(PathEdit::DuplicateSubpath { path: 1, subpath: 0, .. })), "{:?}", st.changes);
        assert_eq!((st.seen.first(), st.seen.last()), (Some(&Seen::Begin), Some(&Seen::Commit)), "{:?}", st.seen);
        let subs = &st.paths[0].subpaths;
        assert_eq!(subs.len(), 2);
        assert_eq!(subs[0], path_a().subpaths[0], "the source stays");
        assert!(subs[1].knots.iter().zip(&subs[0].knots).all(|(copy, source)| near(copy.anchor, source.anchor + Vec2::new(0.0, 50.0))));
        assert_eq!(st.selection, sel(1, &[(1, 0), (1, 1), (1, 2), (1, 3)]), "the copy is selected");
    }

    let mut h = add_anchor();
    let at = h.screen(p(160.0, 60.0));
    h.drag(at, vec2(0.0, 50.0));
    {
        let st = h.state.borrow();
        assert!(matches!(st.changes.last(), Some(PathEdit::DuplicateSubpath { path: 1, subpath: 0, grabbed: Some(_), .. })), "{:?}", st.changes);
        let subs = &st.paths[0].subpaths;
        assert_eq!((subs.len(), &subs[0]), (2, &path_a().subpaths[0]), "the source stays");
        assert_eq!(st.selection, sel(1, &[(1, 0), (1, 1), (1, 2), (1, 3)]), "the copy is selected");
    }

    let mut h = add_anchor();
    click(&mut h, at);
    {
        let st = h.state.borrow();
        assert!(st.deletes.is_empty() && st.changes.is_empty(), "{:?} {:?}", st.deletes, st.changes);
        assert_eq!(st.selection, PathSelection::default());
    }

    // A press that began with ⇧ too does nothing for the whole press, whatever keys are held when the drag starts; one
    // that began with ⌥ alone keeps copying when ⇧ joins it.
    let alt_shift = egui::Modifiers { alt: true, shift: true, ..egui::Modifiers::NONE };
    let mut h = add_anchor();
    h.fixture.hold(alt_shift);
    h.press_at(at);
    h.fixture.hold(egui::Modifiers::ALT);
    h.move_to(at + vec2(0.0, 25.0));
    h.move_to(at + vec2(0.0, 50.0));
    h.release_at(at + vec2(0.0, 50.0));
    {
        let st = h.state.borrow();
        assert!(st.changes.is_empty() && st.seen.is_empty(), "{:?} {:?}", st.changes, st.seen);
        assert_eq!(st.paths, [path_a(), path_b()]);
    }

    let mut h = add_anchor();
    h.press_at(at);
    h.fixture.hold(alt_shift);
    h.move_to(at + vec2(0.0, 25.0));
    h.move_to(at + vec2(0.0, 50.0));
    h.release_at(at + vec2(0.0, 50.0));
    assert!(matches!(h.last_change(), Some(PathEdit::DuplicateSubpath { path: 1, grabbed: Some(_), .. })), "{:?}", h.last_change());

    let mut h = two_paths();
    h.update(|st| st.tool = BezierTool::DeleteAnchor);
    h.fixture.hold(egui::Modifiers::ALT);
    let at = h.screen(segment);
    click(&mut h, at);
    assert!(matches!(h.last_change(), Some(PathEdit::InsertAnchor { path: 1, .. })), "{:?}", h.last_change());
}

// Add Anchor selects and edits the anchors and handles a path has, as Direct Selection does and as the reference
// application measures (PhotoCraft #12708): a click on an anchor selects it and ⇧ adds one, with no edit; a drag moves
// the anchor in one gesture; dragging a smooth anchor's handle turns the other one, ⌥ moves it alone; a click on empty
// canvas deselects the anchors and keeps the path; a click on a segment still adds an anchor; ⌥ on an anchor deletes
// nothing (PhotoCraft #12709).
#[trial]
fn add_anchor_selects_and_edits_existing_anchors_and_handles() {
    let add_anchor = || {
        let mut h = two_paths();
        h.update(|st| st.tool = BezierTool::AddAnchor);
        h
    };
    let click = |h: &mut Harness, at: Pos2| {
        h.press_at(at);
        h.release_at(at);
    };
    let (corner, smooth) = (p(160.0, 60.0), p(260.0, 60.0));

    let mut h = add_anchor();
    let at = h.screen(corner);
    click(&mut h, at);
    assert_eq!(h.state.borrow().selection, sel(1, &[(0, 1)]));
    let at = h.screen(smooth);
    h.fixture.hold(egui::Modifiers::SHIFT);
    click(&mut h, at);
    h.fixture.hold(egui::Modifiers::NONE);
    {
        let st = h.state.borrow();
        assert_eq!(st.selection, sel(1, &[(0, 1), (0, 2)]));
        assert!(st.changes.is_empty() && st.seen.is_empty(), "a click edits nothing: {:?} {:?}", st.changes, st.seen);
        assert_eq!(st.paths, [path_a(), path_b()]);
    }

    // A drag on an anchor moves it with its handles, in one gesture, and adds nothing.
    let mut h = add_anchor();
    let at = h.screen(corner);
    h.drag(at, vec2(30.0, -20.0));
    {
        let st = h.state.borrow();
        assert!(
            matches!(st.changes.last(), Some(PathEdit::MoveAnchors { path: 1, anchors, by }) if anchors == &[kr(1)] && near(Point::ZERO + *by, p(30.0, -20.0))),
            "{:?}",
            st.changes
        );
        assert_eq!((st.seen.first(), st.seen.last()), (Some(&Seen::Begin), Some(&Seen::Commit)), "{:?}", st.seen);
        assert_eq!(st.paths[0].subpaths[0].knots.len(), 4, "no anchor added");
        assert!(near(st.paths[0].subpaths[0].knots[1].anchor, p(190.0, 40.0)));
    }

    // The smooth anchor's out handle, shown once the anchor is selected: a drag turns the in handle opposite, with its
    // length; ⌥ moves the dragged handle alone.
    for alt in [false, true] {
        let mut h = add_anchor();
        let at = h.screen(smooth);
        click(&mut h, at);
        let handle = h.screen(p(290.0, 100.0));
        h.fixture.hold(if alt { egui::Modifiers::ALT } else { egui::Modifiers::NONE });
        h.drag(handle, vec2(0.0, 40.0));
        h.fixture.hold(egui::Modifiers::NONE);
        let st = h.state.borrow();
        assert!(
            matches!(st.changes.last(), Some(PathEdit::MoveHandle { path: 1, knot, side: HandleSide::Out, alone, .. }) if *knot == kr(2) && *alone == alt),
            "{alt}: {:?}",
            st.changes
        );
        let k = st.paths[0].subpaths[0].knots[2];
        assert!(near(k.out_ctrl, p(290.0, 140.0)), "{alt}: {k:?}");
        if alt {
            assert!(near(k.in_ctrl, p(230.0, 20.0)), "the in handle stays: {k:?}");
        } else {
            let (was, is) = (p(230.0, 20.0).distance(p(260.0, 60.0)), k.in_ctrl.distance(k.anchor));
            assert!((was - is).abs() < 1e-6, "the in handle keeps its length: {was} {is}");
            let (o, i) = (k.out_ctrl - k.anchor, k.in_ctrl - k.anchor);
            assert!((o.x * i.y - o.y * i.x).abs() < 1e-6 && o.dot(i) < 0.0, "the in handle turns opposite: {k:?}");
        }
    }

    // A click on empty canvas deselects the anchors and keeps the path, with no edit.
    let mut h = add_anchor();
    h.update(|st| st.selection = sel(1, &[(0, 1)]));
    let empty = h.screen(p(320.0, 250.0));
    click(&mut h, empty);
    {
        let st = h.state.borrow();
        assert_eq!(st.selection, sel(1, &[]));
        assert!(st.changes.is_empty() && st.seen.is_empty(), "{:?} {:?}", st.changes, st.seen);
    }

    // A click on a segment still adds an anchor, the only one selected.
    let at = h.screen(p(110.0, 60.0));
    click(&mut h, at);
    {
        let st = h.state.borrow();
        assert!(matches!(st.changes.last(), Some(PathEdit::InsertAnchor { path: 1, .. })), "{:?}", st.changes);
        assert_eq!(st.selection, sel(1, &[(0, 1)]));
    }

    // ⌥ on an anchor deletes nothing and edits nothing (PhotoCraft #12709).
    let mut h = add_anchor();
    let at = h.screen(corner);
    h.fixture.hold(egui::Modifiers::ALT);
    click(&mut h, at);
    h.fixture.hold(egui::Modifiers::NONE);
    {
        let st = h.state.borrow();
        assert!(st.deletes.is_empty() && st.changes.is_empty(), "{:?} {:?}", st.deletes, st.changes);
        assert_eq!(st.paths, [path_a(), path_b()]);
    }
}

// Add Anchor reaches a segment within 5 screen points, as the reference application does (PhotoCraft #12732): a click
// 2 to 5 points above or below a straight segment adds an anchor and shows the pen with "+", one 5.5 or 6 points away
// adds nothing; Delete Anchor and Direct Selection keep a line's reach.
#[trial]
fn add_anchor_reaches_a_segment_within_5_points() {
    use craft_behavior::{Cursor, CursorBadge, PaintedCursor};
    let segment = p(110.0, 60.0);
    let at_tool = |tool: BezierTool| {
        let mut h = two_paths();
        h.update(|st| st.tool = tool);
        h
    };
    let click = |h: &mut Harness, at: Pos2| {
        h.press_at(at);
        h.release_at(at);
    };
    let pen_plus = |h: &Harness| {
        matches!(
            craft_ui::runtime::cursor::current(h.fixture.ctx()),
            Some(Cursor::Painted(PaintedCursor::Tool { badge: Some(CursorBadge::Add), .. }))
        )
    };
    for off in [2.0_f32, 3.0, 4.5, 5.0, -2.0, -5.0] {
        let mut h = at_tool(BezierTool::AddAnchor);
        let at = h.screen(segment) + vec2(0.0, off);
        h.move_to(at);
        h.fixture.frame(Vec::new());
        assert!(pen_plus(&h), "{off}: the pen with + shows where a click adds");
        click(&mut h, at);
        let st = h.state.borrow();
        assert!(matches!(st.changes.last(), Some(PathEdit::InsertAnchor { path: 1, segment, .. }) if *segment == kr(0)), "{off}: {:?}", st.changes);
        assert_eq!(st.paths[0].subpaths[0].knots.len(), 5, "{off}");
    }
    for off in [5.5_f32, 6.0, -6.0] {
        let mut h = at_tool(BezierTool::AddAnchor);
        let at = h.screen(segment) + vec2(0.0, off);
        h.move_to(at);
        h.fixture.frame(Vec::new());
        assert!(!pen_plus(&h), "{off}: no + past the reach");
        click(&mut h, at);
        let st = h.state.borrow();
        assert!(st.changes.is_empty() && st.seen.is_empty(), "{off}: {:?} {:?}", st.changes, st.seen);
        assert_eq!(st.paths, [path_a(), path_b()], "{off}");
    }
    // The other tools keep a line's reach: 4.5 points from the segment misses it, 3 points hits it.
    for tool in [BezierTool::DeleteAnchor, BezierTool::Direct] {
        let mut h = at_tool(tool);
        let near = h.screen(segment) + vec2(0.0, 3.0);
        h.drag(near, vec2(0.0, FAR));
        assert!(matches!(h.last_change(), Some(PathEdit::BendSegment { path: 1, .. })), "{tool:?}: {:?}", h.last_change());
        let mut h = at_tool(tool);
        let past = h.screen(segment) + vec2(0.0, 4.5);
        h.drag(past, vec2(0.0, FAR));
        assert!(!matches!(h.last_change(), Some(PathEdit::BendSegment { .. })), "{tool:?}: {:?}", h.last_change());
    }
}

// The anchor tools' canvas tool: a press off the paths begins nothing (it never starts a path), and off the paths the
// cursor says what a click does: the arrow for Add Anchor (with "+" under ⌥, PhotoCraft #12709), the pen
// for Delete Anchor with a targeted path, the Convert Point icon, the arrow for Direct Selection and under ⌘, the crosshair when
// the canvas's cursor is precise.
#[trial]
fn the_anchor_tools_take_no_press_off_the_paths_and_show_their_own_cursor() {
    use craft_behavior::{Cursor, CursorBadge, PaintedCursor};
    let empty = p(320.0, 250.0);
    let cursor_at = |h: &mut Harness, mods: egui::Modifiers| {
        let at = h.screen(empty);
        h.fixture.hold(mods);
        h.fixture.frame(vec![pointer::moved(at)]);
        h.fixture.frame(Vec::new());
        h.fixture.hold(egui::Modifiers::NONE);
        craft_ui::runtime::cursor::current(h.fixture.ctx())
    };
    let arrow = Some(Cursor::Painted(PaintedCursor::arrow(false)));

    let mut h = two_paths();
    h.update(|st| {
        st.tool = BezierTool::AddAnchor;
        st.canvas_tool = Some(PathTool::AddAnchor);
    });
    let before = h.state.borrow().paths.clone();
    let at = h.screen(empty);
    h.press_at(at);
    h.fixture.frame(vec![pointer::release(at)]);
    h.fixture.settle();
    assert_eq!(h.state.borrow().tool_gestures, 0, "a press off the paths begins no gesture");
    assert_eq!(h.state.borrow().paths, before);

    assert_eq!(cursor_at(&mut h, egui::Modifiers::NONE), arrow);
    let with_alt = cursor_at(&mut h, egui::Modifiers::ALT);
    assert_eq!(with_alt, Some(Cursor::Painted(PaintedCursor::badged(craft_behavior::CursorIcon::Default, CursorBadge::Add))));
    assert_eq!(cursor_at(&mut h, egui::Modifiers::COMMAND), arrow);

    h.update(|st| {
        st.tool = BezierTool::DeleteAnchor;
        st.canvas_tool = Some(PathTool::DeleteAnchor);
    });
    let delete = cursor_at(&mut h, egui::Modifiers::NONE);
    assert_eq!(delete, arrow);

    h.update(|st| {
        st.tool = BezierTool::Convert;
        st.canvas_tool = Some(PathTool::ConvertPoint);
    });
    let convert = cursor_at(&mut h, egui::Modifiers::NONE);
    assert!(matches!(convert, Some(Cursor::Painted(PaintedCursor::Tool { badge: None, .. }))), "{convert:?}");

    h.update(|st| {
        st.tool = BezierTool::AddAnchor;
        st.canvas_tool = Some(PathTool::AddAnchor);
        st.precise = true;
    });
    assert_eq!(cursor_at(&mut h, egui::Modifiers::NONE), Some(Cursor::Painted(PaintedCursor::Crosshair)));
}

// A secondary click on empty canvas under the tools whose parts cover the canvas (Direct Selection's marquee, Add and
// Delete Anchor's background) is the overlay's to report, for the host's path menu without a point entry, and goes to no
// one else; one on a path part is still reported with its hit. Convert Point covers nothing and leaves it to the
// canvas's tool.
#[trial]
fn a_secondary_click_on_empty_canvas_is_reported_for_the_host_menu() {
    let right_click = |h: &mut Harness, at: Pos2| {
        h.fixture.frame(vec![pointer::moved(at)]);
        h.fixture.frame(vec![pointer::secondary(at, true)]);
        h.fixture.frame(vec![pointer::secondary(at, false)]);
        h.fixture.settle();
    };
    let tools = [
        (BezierTool::Direct, Some(PathTool::DirectSelection)),
        (BezierTool::AddAnchor, Some(PathTool::AddAnchor)),
        (BezierTool::DeleteAnchor, Some(PathTool::DeleteAnchor)),
    ];
    for (tool, canvas_tool) in tools {
        let mut h = two_paths();
        h.update(|st| {
            st.tool = tool;
            st.canvas_tool = canvas_tool;
            st.selection = sel(1, &[]);
        });
        let empty = h.screen(p(320.0, 250.0));
        right_click(&mut h, empty);
        {
            let st = h.state.borrow();
            assert_eq!(st.empty_contexts, vec![empty], "{tool:?}");
            assert!(st.contexts.is_empty() && st.host_contexts.is_empty(), "{tool:?}: {:?} {:?}", st.contexts, st.host_contexts);
        }
        let anchor = h.screen(p(160.0, 60.0));
        right_click(&mut h, anchor);
        let st = h.state.borrow();
        assert_eq!(st.empty_contexts.len(), 1, "{tool:?}: a click on a part is not empty canvas's");
        assert!(
            matches!(st.contexts.as_slice(), [(BezierHit::Anchor { path: 1, knot, .. }, at)] if *knot == kr(1) && *at == anchor),
            "{tool:?}: {:?}",
            st.contexts
        );
    }

    let mut h = two_paths();
    h.update(|st| {
        st.tool = BezierTool::Convert;
        st.canvas_tool = Some(PathTool::ConvertPoint);
        st.selection = sel(1, &[]);
    });
    let empty = h.screen(p(320.0, 250.0));
    right_click(&mut h, empty);
    let st = h.state.borrow();
    assert!(st.empty_contexts.is_empty() && st.contexts.is_empty(), "{:?} {:?}", st.empty_contexts, st.contexts);
    assert_eq!(st.host_contexts, vec![empty], "Convert Point leaves the click to the canvas's tool");
}

// A Direct Selection marquee is a gesture like the other drags: it begins with its drag, a release commits it with the
// anchors inside selected, and Escape cancels it and selects nothing.
#[trial]
fn a_marquee_is_one_gesture_that_escape_cancels() {
    let from = |h: &Harness| h.screen(p(30.0, 30.0));
    let to = |h: &Harness| h.screen(p(180.0, 80.0));

    let mut h = two_paths();
    let (start, end) = (from(&h), to(&h));
    h.drag(start, end - start);
    {
        let st = h.state.borrow();
        assert_eq!(st.selection, sel(1, &[(0, 0), (0, 1)]));
        assert_eq!((st.seen.first(), st.seen.last()), (Some(&Seen::Begin), Some(&Seen::Commit)), "{:?}", st.seen);
    }

    let mut h = two_paths();
    h.update(|st| st.selection = sel(2, &[(0, 0)]));
    let (start, end) = (from(&h), to(&h));
    h.press_at(start);
    h.move_to(start + (end - start) * 0.5);
    h.move_to(end);
    h.fixture.key(egui::Key::Escape, egui::Modifiers::NONE).settle();
    h.release_at(end);
    let st = h.state.borrow();
    assert!(st.seen.contains(&Seen::Cancel) && !st.seen.contains(&Seen::Commit), "{:?}", st.seen);
    assert_eq!(st.selection, sel(2, &[(0, 0)]), "the cancelled marquee selects nothing");
}

// A click on empty canvas deselects the anchors and keeps the path they belong to as the one being edited.
#[trial]
fn a_click_on_empty_canvas_deselects_the_anchors_and_keeps_the_path() {
    let mut h = two_paths();
    h.update(|st| st.selection = sel(1, &[(0, 1)]));
    let empty = h.screen(p(30.0, 30.0));
    h.press_at(empty);
    h.release_at(empty);
    assert_eq!(h.state.borrow().selection, sel(1, &[]));
}

// Convert Point on an anchor that already is a corner still reports the click's edit: the host decides what it makes
// of it.
#[trial]
fn a_convert_click_on_a_corner_reports_its_edit() {
    let mut h = two_paths();
    h.update(|st| st.tool = BezierTool::Convert);
    let corner = h.screen(p(60.0, 60.0));
    h.press_at(corner);
    h.release_at(corner);
    let st = h.state.borrow();
    assert!(matches!(st.changes.last(), Some(PathEdit::Convert { path: 1, out: None, .. })), "{:?}", st.changes);
    assert!(st.seen.contains(&Seen::Set), "{:?}", st.seen);
}

// The Curvature tool with ⌥ (PhotoCraft #12700): a click toggles the anchor, a drag moves it as a corner in one gesture,
// and a corner stays one with the handles it has.
#[trial]
fn alt_under_curvature_toggles_on_a_click_and_drags_a_corner() {
    let mut h = two_paths();
    h.update(|st| st.tool = BezierTool::Curvature);
    h.fixture.hold(egui::Modifiers::ALT);
    let knot = |h: &Harness| h.state.borrow().paths[0].subpaths[0].knots[2];
    let at = h.screen(p(260.0, 60.0));

    // A release far off that shares its frame with the next press is no click and never began a drag.
    let before = knot(&h);
    let off = at + vec2(0.0, 40.0);
    h.press_at(at);
    h.fixture.frame_held(vec![pointer::release(off), pointer::press(off)]);
    h.release_at(off);
    assert_eq!(knot(&h), before, "a jumped press toggles nothing");

    h.press_at(at);
    h.release_at(at);
    assert_eq!(knot(&h), Knot::corner(p(260.0, 60.0)), "the click makes a corner");
    h.press_at(at);
    h.release_at(at);
    assert!(knot(&h).smooth, "and the next one makes it smooth again");

    h.state.borrow_mut().seen.clear();
    h.drag(at, vec2(0.0, 30.0));
    assert_eq!(knot(&h), Knot::corner(p(260.0, 90.0)));
    let seen = h.state.borrow().seen.clone();
    assert_eq!(seen.iter().filter(|s| **s == Seen::Commit).count(), 1, "{seen:?}");
    assert!(!seen.contains(&Seen::Set), "the drag is no click as well: {seen:?}");

    let bent = Knot::new(p(260.0, 90.0), p(230.0, 50.0), p(300.0, 80.0), false);
    h.update(|st| st.paths[0].subpaths[0].knots[2] = bent);
    h.drag(at + vec2(0.0, 30.0), vec2(0.0, -30.0));
    assert_eq!(knot(&h), Knot::new(p(260.0, 60.0), p(230.0, 20.0), p(300.0, 50.0), false), "a corner keeps its handles");
}

// Convert Point with ⌥ held at the press on a corner anchor pulls out one handle only: the dragged one follows the
// pointer, the other stays where it is, and the point is not smooth (PhotoCraft #12740, measured on a closed corner
// square at 100 %: drag from (300,300) by (+50,+30) gives out (350,330) and in (300,300); here path_b's closed
// corner square, from (140,200) by (+50,+30) gives out (190,230) and in (140,200)). The drag preview shows the same
// one-handle result as the committed step.
#[trial]
fn alt_convert_from_a_corner_anchor_pulls_one_handle_only() {
    let mut h = two_paths();
    h.update(|st| st.tool = BezierTool::Convert);
    let at = h.screen(p(140.0, 200.0));
    h.fixture.hold(egui::Modifiers::ALT);
    h.press_at(at);
    h.move_to(at + vec2(25.0, 15.0));
    let near1 = |a: Point, b: Point| a.distance(b) < 1e-6;
    {
        let st = h.state.borrow();
        assert!(matches!(st.changes.last(), Some(PathEdit::Convert { path: 2, out: Some(_), .. })), "{:?}", st.changes);
        let k = st.paths[1].subpaths[0].knots[1];
        assert!(near1(k.out_ctrl, p(165.0, 215.0)) && near1(k.in_ctrl, p(140.0, 200.0)) && !k.smooth, "the preview keeps the other handle: {k:?}");
    }
    h.move_to(at + vec2(50.0, 30.0));
    h.release_at(at + vec2(50.0, 30.0));
    h.fixture.hold(egui::Modifiers::NONE);
    let st = h.state.borrow();
    let k = st.paths[1].subpaths[0].knots[1];
    assert!(near1(k.out_ctrl, p(190.0, 230.0)) && near1(k.in_ctrl, p(140.0, 200.0)) && !k.smooth, "{k:?}");
    // A closed subpath's neighbours keep their knots (the issue's Done-when).
    assert_eq!(st.paths[1].subpaths[0].knots[0], Knot::corner(p(60.0, 200.0)));
    assert_eq!(st.paths[1].subpaths[0].knots[2], Knot::corner(p(140.0, 260.0)));
    // One gesture, one commit; the press selects the anchor as Convert Point's press does today.
    assert_eq!(st.seen.iter().filter(|s| **s == Seen::Begin).count(), 1, "{:?}", st.seen);
    assert_eq!((st.seen.first(), st.seen.last()), (Some(&Seen::Begin), Some(&Seen::Commit)), "{:?}", st.seen);
    assert_eq!(st.selection, sel(2, &[(0, 1)]), "the press still selects the anchor");
}

// A Convert Point drag without ⌥ keeps today's mirrored smooth pair (guard test, passes before and after).
#[trial]
fn a_convert_drag_without_alt_keeps_the_mirrored_pair() {
    let mut h = two_paths();
    h.update(|st| st.tool = BezierTool::Convert);
    let at = h.screen(p(140.0, 200.0));
    h.drag(at, vec2(50.0, 30.0));
    let st = h.state.borrow();
    let near1 = |a: Point, b: Point| a.distance(b) < 1e-6;
    assert!(matches!(st.changes.last(), Some(PathEdit::Convert { path: 2, out: Some(o), .. }) if near1(*o, p(190.0, 230.0))), "{:?}", st.changes);
    let k = st.paths[1].subpaths[0].knots[1];
    assert!(near1(k.out_ctrl, p(190.0, 230.0)) && near1(k.in_ctrl, p(90.0, 170.0)) && k.smooth, "{k:?}");
}

// The ⌥ presses the issue lists as not measured keep today's mirrored pair: on a smooth anchor, with ⇧ held as
// well, and on either end anchor of an open subpath (its first, knot 0, and its last, `knot + 1 == len`; guards,
// each passes before and after).
#[trial]
fn alt_convert_keeps_todays_pair_for_the_unmeasured_presses() {
    let near1 = |a: Point, b: Point| a.distance(b) < 1e-6;
    let cases = [
        ("smooth anchor", 1u64, (260.0, 60.0), (0, 2), (310.0, 90.0), (210.0, 30.0)),
        ("corner with ⌥⇧", 2, (140.0, 200.0), (0, 1), (190.0, 230.0), (90.0, 170.0)),
        ("open subpath first anchor", 1, (60.0, 60.0), (0, 0), (110.0, 90.0), (10.0, 30.0)),
        ("open subpath last anchor", 1, (340.0, 160.0), (0, 3), (390.0, 190.0), (290.0, 130.0)),
    ];
    for (name, path, at, knot, out, in_ctrl) in cases {
        let mut h = two_paths();
        h.update(|st| st.tool = BezierTool::Convert);
        let mods = if name.contains('⇧') { egui::Modifiers::ALT | egui::Modifiers::SHIFT } else { egui::Modifiers::ALT };
        let at = h.screen(p(at.0, at.1));
        h.fixture.hold(mods);
        h.drag(at, vec2(50.0, 30.0));
        h.fixture.hold(egui::Modifiers::NONE);
        let st = h.state.borrow();
        let k = st.paths.iter().find(|e| e.key == path).expect("path").subpaths[0].knots[knot.1];
        assert!(near1(k.out_ctrl, p(out.0, out.1)) && near1(k.in_ctrl, p(in_ctrl.0, in_ctrl.1)) && k.smooth, "{name}: {k:?}");
    }
}

// The emitted edit carries the flag for exactly the measured press: ⌥ at the press on a corner anchor of a closed
// subpath sets it; a plain press, an ⌥ click (its `None` corner) and the not-measured ⌥ presses leave it false.
#[trial]
fn the_alt_convert_press_emits_the_alone_flag() {
    let last = |h: &mut Harness, at: Point, mods: egui::Modifiers| {
        h.update(|st| st.tool = BezierTool::Convert);
        let at = h.screen(at);
        h.fixture.hold(mods);
        h.drag(at, vec2(50.0, 30.0));
        h.fixture.hold(egui::Modifiers::NONE);
        h.last_change()
    };
    assert!(matches!(
        last(&mut two_paths(), p(140.0, 200.0), egui::Modifiers::ALT),
        Some(PathEdit::Convert { path: 2, out: Some(_), alone: true, .. })
    ));
    assert!(matches!(
        last(&mut two_paths(), p(140.0, 200.0), egui::Modifiers::NONE),
        Some(PathEdit::Convert { path: 2, out: Some(_), alone: false, .. })
    ));
    assert!(matches!(
        last(&mut two_paths(), p(140.0, 200.0), egui::Modifiers::ALT | egui::Modifiers::SHIFT),
        Some(PathEdit::Convert { path: 2, out: Some(_), alone: false, .. })
    ));
    assert!(matches!(
        last(&mut two_paths(), p(260.0, 60.0), egui::Modifiers::ALT),
        Some(PathEdit::Convert { path: 1, out: Some(_), alone: false, .. })
    ));
    assert!(matches!(
        last(&mut two_paths(), p(60.0, 60.0), egui::Modifiers::ALT),
        Some(PathEdit::Convert { path: 1, out: Some(_), alone: false, .. })
    ));
    assert!(matches!(
        last(&mut two_paths(), p(340.0, 160.0), egui::Modifiers::ALT),
        Some(PathEdit::Convert { path: 1, out: Some(_), alone: false, .. })
    ));
    let mut h = two_paths();
    h.update(|st| st.tool = BezierTool::Convert);
    let at = h.screen(p(140.0, 200.0));
    h.fixture.hold(egui::Modifiers::ALT);
    h.press_at(at);
    h.release_at(at);
    h.fixture.hold(egui::Modifiers::NONE);
    assert!(matches!(h.last_change(), Some(PathEdit::Convert { path: 2, out: None, alone: false, .. })), "{:?}", h.last_change());
}

// The Pen with ⌥ is Convert Point: `PathMode::resolve` gives the overlay `BezierTool::Convert` for that press (the
// ⌥ row comes before the Pen's Auto Add/Delete), so it takes today's one-handle rule too. PhotoCraft #12740 measured
// the Convert Point tool, not this route: unmeasured but changed, and pinned here.
#[trial]
fn the_pen_with_alt_runs_convert_and_pulls_one_handle_too() {
    let mode = PathMode::resolve(PathTool::Pen, Mods::ALT, false, true);
    assert_eq!(mode.bezier, BezierTool::Convert, "the Pen with ⌥ runs the overlay's Convert tool");
    assert_eq!(mode.draft, Some(PenMode::Pen), "and keeps the pen draft shown");
    let mut h = two_paths();
    h.update(|st| st.tool = mode.bezier);
    let at = h.screen(p(140.0, 200.0));
    h.fixture.hold(egui::Modifiers::ALT);
    h.drag(at, vec2(50.0, 30.0));
    h.fixture.hold(egui::Modifiers::NONE);
    assert!(matches!(h.last_change(), Some(PathEdit::Convert { path: 2, out: Some(_), alone: true, .. })), "{:?}", h.last_change());
    let st = h.state.borrow();
    let k = st.paths[1].subpaths[0].knots[1];
    assert!(near(k.out_ctrl, p(190.0, 230.0)) && near(k.in_ctrl, p(140.0, 200.0)) && !k.smooth, "one handle out, the other stays: {k:?}");
}

// The flag follows the modifiers held at the press: ⌥ at the press and released mid-drag still latches it, so the
// preview and the commit both pull out one handle only; ⌥ pressed mid-drag on a press that began without it keeps
// today's mirrored pair. Releasing or pressing ⌥ during a drag is a not-measured case per PhotoCraft #12740: the
// latch is the Add Anchor ⌥ pattern (#2284), and the second half is a guard that passes before and after.
#[trial]
fn the_alone_flag_latches_at_the_press_and_survives_alt_released_mid_drag() {
    let gesture = |h: &mut Harness, mods: [egui::Modifiers; 2]| {
        let at = h.screen(p(140.0, 200.0));
        h.fixture.hold(mods[0]);
        h.press_at(at);
        h.move_to(at + vec2(25.0, 15.0));
        h.fixture.hold(mods[1]);
        h.move_to(at + vec2(50.0, 30.0));
        h.release_at(at + vec2(50.0, 30.0));
        h.fixture.hold(egui::Modifiers::NONE);
    };
    // ⌥ at the press, released before the release: still one handle.
    let mut h = two_paths();
    h.update(|st| st.tool = BezierTool::Convert);
    gesture(&mut h, [egui::Modifiers::ALT, egui::Modifiers::NONE]);
    {
        let st = h.state.borrow();
        assert!(matches!(st.changes.last(), Some(PathEdit::Convert { path: 2, out: Some(_), alone: true, .. })), "{:?}", st.changes);
        let k = st.paths[1].subpaths[0].knots[1];
        assert!(near(k.out_ctrl, p(190.0, 230.0)) && near(k.in_ctrl, p(140.0, 200.0)) && !k.smooth, "the released ⌥ does not undo the latch: {k:?}");
        assert_eq!((st.seen.first(), st.seen.last()), (Some(&Seen::Begin), Some(&Seen::Commit)), "{:?}", st.seen);
        assert_eq!(st.seen.iter().filter(|s| **s == Seen::Begin).count(), 1, "{:?}", st.seen);
    }
    // No ⌥ at the press, ⌥ held mid-drag: today's mirrored pair.
    let mut h = two_paths();
    h.update(|st| st.tool = BezierTool::Convert);
    gesture(&mut h, [egui::Modifiers::NONE, egui::Modifiers::ALT]);
    let st = h.state.borrow();
    assert!(matches!(st.changes.last(), Some(PathEdit::Convert { path: 2, out: Some(_), alone: false, .. })), "{:?}", st.changes);
    let k = st.paths[1].subpaths[0].knots[1];
    assert!(near(k.out_ctrl, p(190.0, 230.0)) && near(k.in_ctrl, p(90.0, 170.0)) && k.smooth, "the mid-drag ⌥ does not latch: {k:?}");
}

/// The overlay's tool for the host's `tool` with `mods` held, as [`PathMode::resolve`] gives it; with ⌘ the pen draft,
/// while `drawing`, shows and takes no press.
fn resolved(tool: PathTool, mods: Mods, drawing: bool) -> BezierTool {
    let mode = PathMode::resolve(tool, mods, drawing, true);
    assert!(!mode.draft_senses && mode.draft.is_some() == drawing, "{tool:?}: {mode:?}");
    mode.bezier
}

const CMD_ALT: Mods = Mods { cmd: true, alt: true, ..Mods::NONE };

/// The cursor over `at` with `mods` held.
fn cursor_over(h: &mut Harness, at: Point, mods: egui::Modifiers) -> Option<craft_behavior::Cursor> {
    let at = h.screen(at);
    h.fixture.hold(mods);
    h.fixture.frame(vec![pointer::moved(at)]);
    h.fixture.frame(Vec::new());
    h.fixture.hold(egui::Modifiers::NONE);
    craft_ui::runtime::cursor::current(h.fixture.ctx())
}

// The Pen with ⌘⌥ is Convert Point over anchors and handles, as Photoshop's is (⌘ makes it Direct Selection, whose
// ⌘⌥ over an anchor is Convert Point): the cursor there is Convert Point's, a drag from a corner anchor pulls out its
// handles and a drag of a handle moves that handle alone. With ⌘ alone the same drag moves the anchor.
#[trial]
fn command_option_under_the_pen_converts_anchors_and_handles() {
    let cmd_alt = egui::Modifiers::COMMAND | egui::Modifiers::ALT;
    let (corner, empty) = (p(160.0, 60.0), p(320.0, 250.0));
    let mut h = two_paths();
    h.update(|st| (st.tool, st.canvas_tool) = (BezierTool::Convert, Some(PathTool::ConvertPoint)));
    let convert_cursor = cursor_over(&mut h, empty, egui::Modifiers::NONE);
    assert!(convert_cursor.is_some());

    let mut h = two_paths();
    h.update(|st| st.tool = resolved(PathTool::Pen, CMD_ALT, false));
    assert_eq!(cursor_over(&mut h, corner, cmd_alt), convert_cursor);
    let at = h.screen(corner);
    h.fixture.hold(cmd_alt);
    h.drag(at, vec2(FAR, FAR));
    h.fixture.hold(egui::Modifiers::NONE);
    {
        let st = h.state.borrow();
        assert!(matches!(st.changes.last(), Some(PathEdit::Convert { path: 1, out: Some(_), .. })), "{:?}", st.changes);
        let k = st.paths[0].subpaths[0].knots[1];
        assert!(near(k.anchor, corner) && !near(k.out_ctrl, corner) && !near(k.in_ctrl, corner) && k.smooth, "{k:?}");
        assert_eq!(st.paths[1], path_b());
    }

    let (handle, other) = (p(290.0, 100.0), p(230.0, 20.0));
    let mut h = two_paths();
    h.update(|st| (st.tool, st.selection) = (resolved(PathTool::Pen, CMD_ALT, false), sel(1, &[(0, 2)])));
    assert_eq!(cursor_over(&mut h, handle, cmd_alt), convert_cursor);
    let at = h.screen(handle);
    h.fixture.hold(cmd_alt);
    h.drag(at, vec2(FAR, 0.0));
    h.fixture.hold(egui::Modifiers::NONE);
    {
        let st = h.state.borrow();
        assert!(matches!(st.changes.last(), Some(PathEdit::MoveHandle { path: 1, alone: true, .. })), "{:?}", st.changes);
        let k = st.paths[0].subpaths[0].knots[2];
        assert!(!near(k.out_ctrl, handle) && near(k.in_ctrl, other) && !k.smooth, "{k:?}");
    }

    let mut h = two_paths();
    h.update(|st| st.tool = resolved(PathTool::Pen, Mods::CMD, false));
    assert_ne!(cursor_over(&mut h, corner, egui::Modifiers::COMMAND), convert_cursor);
    let at = h.screen(corner);
    h.fixture.hold(egui::Modifiers::COMMAND);
    h.drag(at, vec2(FAR, FAR));
    h.fixture.hold(egui::Modifiers::NONE);
    assert!(matches!(h.last_change(), Some(PathEdit::MoveAnchors { path: 1, anchors, .. }) if anchors == vec![kr(1)]), "{:?}", h.last_change());
}

// Direct Selection with ⌘⌥ is Convert Point over an anchor too: a click on a smooth anchor makes it a corner. So is the
// ⌘⌥ of the Pen and the Curvature Pen on the path being drawn, which the host passes as a path that takes no copies.
#[trial]
fn command_option_converts_an_anchor_under_direct_selection_and_on_the_pen_draft() {
    let smooth = p(260.0, 60.0);
    for (tool, drawing) in [(PathTool::DirectSelection, false), (PathTool::Pen, true), (PathTool::Curvature, true)] {
        let path = if drawing { path_a().copies(false) } else { path_a() };
        let mut h = harness(vec![path]);
        h.update(|st| st.tool = resolved(tool, CMD_ALT, drawing));
        let at = h.screen(smooth);
        h.fixture.hold(egui::Modifiers::COMMAND | egui::Modifiers::ALT);
        h.press_at(at);
        h.release_at(at);
        h.fixture.hold(egui::Modifiers::NONE);
        let st = h.state.borrow();
        assert!(matches!(st.changes.last(), Some(PathEdit::Convert { path: 1, out: None, .. })), "{tool:?}: {:?}", st.changes);
        let k = st.paths[0].subpaths[0].knots[2];
        assert!(!k.smooth && near(k.in_ctrl, smooth) && near(k.out_ctrl, smooth), "{tool:?}: {k:?}");
    }
}

// ⌘⌥ on a segment is Direct Selection's ⌥ under the Pen and under Direct Selection alike: a drag moves a copy of the
// subpath, as Photoshop's ⌘⌥ drag copies the path (the ⌘ is the one that makes the pointer Direct Selection, not a
// key held on top of ⌥), and a click selects the subpath. The pen draft takes no copies: its subpath moves.
#[trial]
fn command_option_on_a_segment_copies_its_subpath_under_the_pen_and_direct_selection() {
    let cmd_alt = egui::Modifiers::COMMAND | egui::Modifiers::ALT;
    let on_square = p(100.0, 200.0);
    for tool in [PathTool::Pen, PathTool::DirectSelection] {
        let mut h = harness(vec![path_b()]);
        h.update(|st| st.tool = resolved(tool, CMD_ALT, false));
        let at = h.screen(on_square);
        h.fixture.hold(cmd_alt);
        h.drag(at, vec2(0.0, 80.0));
        h.fixture.hold(egui::Modifiers::NONE);
        let st = h.state.borrow();
        assert!(matches!(st.changes.last(), Some(PathEdit::DuplicateSubpath { path: 2, subpath: 0, .. })), "{tool:?}: {:?}", st.changes);
        assert_eq!(st.paths[0].subpaths.len(), 3, "{tool:?}");
        assert_eq!(st.paths[0].subpaths[..2], path_b().subpaths[..], "{tool:?}: the source stays");
    }

    let mut h = harness(vec![path_b()]);
    h.update(|st| st.tool = resolved(PathTool::Pen, CMD_ALT, false));
    let at = h.screen(on_square);
    h.fixture.hold(cmd_alt);
    h.press_at(at);
    h.release_at(at);
    h.fixture.hold(egui::Modifiers::NONE);
    {
        let st = h.state.borrow();
        assert_eq!(st.selection, sel(2, &[(0, 0), (0, 1), (0, 2), (0, 3)]));
        assert_eq!(st.paths, [path_b()]);
    }

    let mut h = harness(vec![path_b().copies(false)]);
    h.update(|st| st.tool = resolved(PathTool::Pen, CMD_ALT, true));
    let at = h.screen(on_square);
    h.fixture.hold(cmd_alt);
    h.drag(at, vec2(0.0, 80.0));
    h.fixture.hold(egui::Modifiers::NONE);
    let st = h.state.borrow();
    assert!(matches!(st.changes.last(), Some(PathEdit::MoveAnchors { path: 2, anchors, .. }) if anchors.len() == 4), "{:?}", st.changes);
    assert_eq!(st.paths[0].subpaths.len(), 2);
}

// The arrow keys nudge the selected anchors, ⇧ by a larger step; each press is one edit, and with the path targeted
// but no anchor selected they move nothing.
#[trial]
fn arrow_keys_nudge_the_selected_anchors_and_shift_nudges_farther() {
    let mut h = two_paths();
    // The canvas, then the overlay. Focus arriving at an anchor selects it, so the selection is emptied after.
    h.fixture.key(egui::Key::Tab, egui::Modifiers::NONE).key(egui::Key::Tab, egui::Modifiers::NONE).settle();
    h.update(|st| st.selection = sel(1, &[]));
    h.fixture.key(egui::Key::ArrowRight, egui::Modifiers::NONE).settle();
    assert!(h.state.borrow().changes.is_empty(), "nothing selected, nothing moves: {:?}", h.state.borrow().changes);
    h.update(|st| st.selection = sel(1, &[(0, 1), (0, 2)]));
    h.fixture.key(egui::Key::ArrowRight, egui::Modifiers::NONE).settle();
    let Some(PathEdit::MoveAnchors { anchors, by: small, .. }) = h.last_change() else { panic!("{:?}", h.last_change()) };
    assert_eq!(anchors, vec![kr(1), kr(2)]);
    assert!(small.x > 0.0 && small.y == 0.0, "{small:?}");
    h.fixture.key(egui::Key::ArrowRight, egui::Modifiers::SHIFT).settle();
    let Some(PathEdit::MoveAnchors { by: far, .. }) = h.last_change() else { panic!("{:?}", h.last_change()) };
    assert!(far.x > small.x, "{small:?} {far:?}");
    assert_eq!(h.state.borrow().changes.len(), 2, "one edit per press");
    // The arrows of Add Anchor and Delete Anchor move the selected anchor too (PhotoCraft #33092, #33474).
    for (tool, edits) in [(BezierTool::AddAnchor, 3), (BezierTool::DeleteAnchor, 4)] {
        h.update(|st| (st.tool, st.selection) = (tool, sel(1, &[(0, 1)])));
        h.fixture.key(egui::Key::ArrowRight, egui::Modifiers::NONE).settle();
        let st = h.state.borrow();
        assert!(matches!(st.changes.last(), Some(PathEdit::MoveAnchors { anchors, .. }) if *anchors == [kr(1)]), "{tool:?}: {:?}", st.changes);
        assert_eq!(st.changes.len(), edits, "{tool:?}");
    }
}

// Escape on a focused anchor leaves the anchor selection and the targeted path under Direct, Convert and Curvature; it
// goes on to the window. A key still reaches the overlay afterwards.
#[trial]
fn escape_on_a_focused_anchor_keeps_the_selection() {
    for tool in [BezierTool::Direct, BezierTool::Convert, BezierTool::Curvature] {
        let mut h = two_paths();
        h.update(|st| (st.tool, st.selection) = (tool, sel(1, &[(0, 1)])));
        h.fixture.key(egui::Key::Tab, egui::Modifiers::NONE).key(egui::Key::Tab, egui::Modifiers::NONE).settle();
        let before = h.state.borrow().selection.clone();
        assert!(before != PathSelection::default(), "{tool:?}: an anchor is selected");
        h.fixture.key(egui::Key::Escape, egui::Modifiers::NONE).settle();
        assert_eq!(h.state.borrow().selection, before, "{tool:?}: Escape keeps the selection");
        h.fixture.key(egui::Key::ArrowRight, egui::Modifiers::NONE).settle();
        assert!(h.last_change().is_some(), "{tool:?}: the overlay still has the keys");
    }
}

// A press belongs to the tool it began under: switching the host's tool in the middle of a drag leaves the drag its
// own, and it commits as that tool's edit.
#[trial]
fn a_press_keeps_the_tool_it_began_under_across_a_tool_switch() {
    let mut h = two_paths();
    let anchor = h.screen(p(160.0, 60.0));
    h.press_at(anchor);
    h.move_to(anchor + vec2(FAR * 0.5, FAR * 0.5));
    h.update(|st| st.tool = BezierTool::Anchors);
    h.move_to(anchor + vec2(FAR, FAR));
    h.release_at(anchor + vec2(FAR, FAR));
    let st = h.state.borrow();
    assert_eq!(st.seen.last(), Some(&Seen::Commit), "{:?}", st.seen);
    assert!(matches!(st.changes.last(), Some(PathEdit::MoveAnchors { path: 1, .. })), "{:?}", st.changes);
}

// The parts follow the press's tool too: a marquee begun under Direct Selection keeps its part when the host switches
// to a tool that declares none, and its release selects the anchors it encloses.
#[trial]
fn a_tool_switch_mid_press_keeps_the_parts_the_press_began_with() {
    let mut h = two_paths();
    let (start, end) = (h.screen(p(30.0, 30.0)), h.screen(p(180.0, 80.0)));
    h.press_at(start);
    h.move_to(start + (end - start) * 0.5);
    h.update(|st| st.tool = BezierTool::Anchors);
    h.move_to(end);
    h.release_at(end);
    let st = h.state.borrow();
    assert_eq!(st.seen.last(), Some(&Seen::Commit), "{:?}", st.seen);
    assert_eq!(st.selection, sel(1, &[(0, 0), (0, 1)]));
}

// The parts follow the paths the press began on: a host that binds other paths after the press (its tool follows a
// modifier let go before the drag) leaves the press its part, and the drag commits as an edit of the pressed path.
#[trial]
fn a_press_keeps_the_paths_it_began_on_when_the_host_binds_others() {
    let mut h = two_paths();
    let anchor = h.screen(p(60.0, 200.0));
    h.press_at(anchor);
    h.update(|st| {
        st.paths.remove(0);
    });
    h.move_to(anchor + vec2(FAR * 0.5, FAR * 0.5));
    h.move_to(anchor + vec2(FAR, FAR));
    h.release_at(anchor + vec2(FAR, FAR));
    let st = h.state.borrow();
    assert_eq!(st.seen.first(), Some(&Seen::Begin), "{:?}", st.seen);
    assert_eq!(st.seen.last(), Some(&Seen::Commit), "{:?}", st.seen);
    assert!(matches!(st.changes.last(), Some(PathEdit::MoveAnchors { path: 2, .. })), "{:?}", st.changes);
}

// A press the host cancels (its target went away) ends as Escape ends one: the gesture is cancelled and its release
// reports nothing. The cancel restores nothing (the host's state moved under the press), so the paths stay where the
// drag left them and the drag goes no further.
#[trial]
fn a_cancelled_press_reports_nothing_on_release() {
    let mut h = two_paths();
    let anchor = h.screen(p(160.0, 60.0));
    h.press_at(anchor);
    h.move_to(anchor + vec2(FAR * 0.5, FAR * 0.5));
    let (before, changes) = (h.state.borrow().paths.clone(), h.state.borrow().changes.len());
    assert!(changes > 0, "the drag moved the anchor before the cancel");
    let overlay = h.state.borrow().id;
    cancel_press_of(h.fixture.ctx(), overlay);
    h.move_to(anchor + vec2(FAR, FAR));
    h.release_at(anchor + vec2(FAR, FAR));
    let st = h.state.borrow();
    assert!(st.seen.contains(&Seen::Cancel), "{:?}", st.seen);
    assert!(!st.seen.contains(&Seen::Commit) && !st.seen.contains(&Seen::Set), "{:?}", st.seen);
    assert_eq!(st.changes.len(), changes, "{:?}", st.changes);
    assert_eq!(st.paths, before);
}

// ---- which subpaths draw their anchors (PhotoCraft #13218) ----

/// Path 1 of the measured document: four subpaths — a closed square A, an open line B, an open S-curve C and a
/// closed circle D.
fn path_four() -> EditPath {
    let square = [(60.0, 60.0), (160.0, 60.0), (160.0, 160.0), (60.0, 160.0)].map(|(x, y)| Knot::corner(p(x, y)));
    let line = [(220.0, 60.0), (300.0, 60.0)].map(|(x, y)| Knot::corner(p(x, y)));
    let curve =
        vec![Knot::new(p(80.0, 200.0), p(80.0, 200.0), p(120.0, 170.0), false), Knot::new(p(160.0, 200.0), p(120.0, 230.0), p(160.0, 200.0), false)];
    let circle = vec![
        Knot::smooth(p(220.0, 160.0), p(255.0, 160.0)),
        Knot::smooth(p(260.0, 200.0), p(260.0, 235.0)),
        Knot::smooth(p(220.0, 240.0), p(185.0, 240.0)),
        Knot::smooth(p(180.0, 200.0), p(180.0, 165.0)),
    ];
    let subpaths = vec![
        EditSubpath::new(square.to_vec(), true),
        EditSubpath::new(line.to_vec(), false),
        EditSubpath::new(curve, false),
        EditSubpath::new(circle, true),
    ];
    EditPath::new(1, subpaths)
}

/// Rectangle 1: a shape layer's path of four corner anchors, which the selection does not target.
fn rectangle_one() -> EditPath {
    let corners = [(300.0, 190.0), (360.0, 190.0), (360.0, 260.0), (300.0, 260.0)].map(|(x, y)| Knot::corner(p(x, y)));
    EditPath::new(2, vec![EditSubpath::new(corners.to_vec(), true)])
}

/// The measured document: Path 1 and, drawn after it, Rectangle 1.
fn document() -> Vec<EditPath> {
    vec![path_four(), rectangle_one()]
}

/// The selection with the per-subpath anchor rule asked for.
fn per_subpath(selection: PathSelection) -> PathSelection {
    selection.subpath_anchors(SubpathAnchors::Selected)
}

/// Every anchor point of `path`, in path order.
fn every_anchor(path: &EditPath) -> Vec<Point> {
    path.knot_refs().filter_map(|knot| path.knot(knot)).map(|knot| knot.anchor).collect()
}

/// The anchor points of subpath `subpath` of `path`.
fn anchors_of(path: &EditPath, subpath: usize) -> Vec<Point> {
    path.subpaths[subpath].knots.iter().map(|knot| knot.anchor).collect()
}

/// A shape the frame paints for the anchors and handles: the one mesh of every mark, or a lone square of the handle
/// side.
fn is_mark(shape: &egui::Shape) -> bool {
    let bounds = shape.visual_bounding_rect();
    matches!(shape, egui::Shape::Mesh(_)) || (bounds.width() <= 12.0 && bounds.height() <= 12.0)
}

/// The corners of every triangle of the marks mesh.
fn mark_triangles(shapes: &[egui::Shape]) -> Vec<[Pos2; 3]> {
    shapes
        .iter()
        .filter_map(|shape| if let egui::Shape::Mesh(mesh) = shape { Some(mesh) } else { None })
        .flat_map(|mesh| {
            mesh.indices.as_chunks::<3>().0.iter().filter_map(|tri| {
                let corner = |i: u32| mesh.vertices.get(usize::try_from(i).ok()?).map(|v| v.pos);
                Some([corner(tri[0])?, corner(tri[1])?, corner(tri[2])?])
            })
        })
        .collect()
}

/// Whether the triangles lying wholly within a mark's reach of `at` reach out from it on every side, as a mark's square
/// or circle does; an outline or a handle line through `at` reaches out along itself only.
fn mark_at(triangles: &[[Pos2; 3]], at: Pos2) -> bool {
    let within = |q: &Pos2| (q.x - at.x).abs() <= 10.0 && (q.y - at.y).abs() <= 10.0;
    let corners: Vec<Pos2> = triangles.iter().filter(|tri| tri.iter().all(within)).flatten().copied().collect();
    let reaches = |side: fn(Pos2, Pos2) -> bool| corners.iter().any(|&q| side(q, at));
    reaches(|q, at| q.x < at.x - 2.5) && reaches(|q, at| q.x > at.x + 2.5) && reaches(|q, at| q.y < at.y - 2.5) && reaches(|q, at| q.y > at.y + 2.5)
}

/// The points of `want` the frame paints an anchor mark at, in the order they were asked for.
fn anchors_painted(h: &mut Harness, want: &[Point]) -> Vec<Point> {
    let shapes = h.fixture.frame_shapes();
    let triangles = mark_triangles(&shapes);
    want.iter()
        .filter(|&&at| {
            let at = h.screen(at);
            mark_at(&triangles, at)
                || shapes.iter().any(|shape| {
                    !matches!(shape, egui::Shape::Mesh(_)) && is_mark(shape) && (shape.visual_bounding_rect().center() - at).length() < 1.0
                })
        })
        .copied()
        .collect()
}

/// What the frame paints besides anchor and handle squares: the outlines, as text.
fn outlines_painted(h: &mut Harness) -> Vec<String> {
    h.fixture.frame_shapes().iter().filter(|shape| !is_mark(shape)).map(|shape| format!("{shape:?}")).collect()
}

// The measured first row: Path 1 targeted with nothing clicked draws no anchor at all, Rectangle 1's corners with it,
// while the outlines of both stay.
#[trial]
fn a_targeted_path_nothing_is_clicked_on_draws_no_anchor_of_any_path() {
    let (path, rect) = (path_four(), rectangle_one());
    let all: Vec<Point> = every_anchor(&path).into_iter().chain(every_anchor(&rect)).collect();
    let mut h = harness(document());
    h.update(|st| st.selection = per_subpath(sel(1, &[])));
    assert_eq!(anchors_painted(&mut h, &all), Vec::new(), "no anchor of Path 1 or Rectangle 1 draws");
    let mut host_rule = harness(document());
    host_rule.update(|st| st.selection = sel(1, &[]));
    assert_eq!(outlines_painted(&mut h), outlines_painted(&mut host_rule), "the outlines of every shown path stay");
    assert_eq!(anchors_painted(&mut host_rule, &all), all, "and a host that does not ask for the rule draws them all");
}

// The measured second row: after a click on an anchor of A, A's anchors draw and none of B, C, D or Rectangle 1; the
// selection the press reports keeps the rule the host asked for.
#[trial]
fn a_selected_anchor_draws_only_the_anchors_of_its_subpath() {
    let (path, rect) = (path_four(), rectangle_one());
    let mut h = harness(document());
    let hidden: Vec<Point> = (1..4).flat_map(|subpath| anchors_of(&path, subpath)).chain(every_anchor(&rect)).collect();
    h.update(|st| st.selection = per_subpath(sel(1, &[(0, 1)])));
    assert_eq!(anchors_painted(&mut h, &anchors_of(&path, 0)), anchors_of(&path, 0), "A draws all its anchors");
    assert_eq!(anchors_painted(&mut h, &hidden), Vec::new(), "B, C, D and Rectangle 1 draw none");
    let at = h.screen(p(160.0, 160.0));
    h.press_at(at);
    h.release_at(at);
    assert_eq!(h.state.borrow().selection, per_subpath(sel(1, &[(0, 2)])), "the press's selection keeps the rule");
}

// The measured third row: a click on a straight segment of A draws A's anchors with no anchor selected, and a path
// the selection does not edit still draws none.
#[trial]
fn a_clicked_segment_draws_the_anchors_of_its_own_subpath() {
    let (path, rect) = (path_four(), rectangle_one());
    let mut h = harness(document());
    let segment = PathSelection::new(Some(1), Vec::new(), Some(KnotRef::new(0, 1)));
    let hidden: Vec<Point> = (1..4).flat_map(|subpath| anchors_of(&path, subpath)).chain(every_anchor(&rect)).collect();
    h.update(|st| st.selection = per_subpath(segment.clone()));
    assert_eq!(anchors_painted(&mut h, &anchors_of(&path, 0)), anchors_of(&path, 0), "the clicked subpath draws");
    assert_eq!(anchors_painted(&mut h, &hidden), Vec::new(), "and nothing else does");
    // Driven by the pointer: a click on A's right edge selects the segment and no anchor.
    let mut h = harness(document());
    h.update(|st| st.selection = per_subpath(sel(1, &[])));
    let at = h.screen(p(160.0, 100.0));
    h.press_at(at);
    h.release_at(at);
    let st = h.state.borrow();
    assert_eq!(st.selection, per_subpath(segment), "the click reports the segment, with the rule");
    assert!(st.changes.is_empty() && st.seen.is_empty(), "a click edits nothing: {:?} {:?}", st.changes, st.seen);
}

// A hidden anchor stays a part: a press on B's first anchor, which draws nothing, grabs it and moves it, and the
// subpath draws once the press has a selected anchor on it.
#[trial]
fn a_press_takes_a_hidden_anchor_and_its_subpath_draws_after_it() {
    let mut h = harness(document());
    h.update(|st| st.selection = per_subpath(sel(1, &[])));
    let at = h.screen(p(220.0, 60.0));
    assert_eq!(anchors_painted(&mut h, &[p(220.0, 60.0)]), Vec::new(), "the anchor draws nothing before the press");
    h.drag(at, vec2(0.0, FAR));
    {
        let st = h.state.borrow();
        assert!(
            matches!(&st.changes.last(), Some(PathEdit::MoveAnchors { path: 1, anchors, by }) if *anchors == vec![KnotRef::new(1, 0)] && (by.y - 20.0).abs() < 1e-3),
            "{:?}",
            st.changes
        );
        assert_eq!(st.selection, per_subpath(sel(1, &[(1, 0)])), "the press selects the anchor it hit");
    }
    let moved = h.state.borrow().paths[0].clone();
    assert_eq!(anchors_painted(&mut h, &anchors_of(&moved, 1)), anchors_of(&moved, 1), "and its subpath draws from then on");
}

// A marquee around anchors that draw nothing selects them (measured: hit-testing keeps working on hidden subpaths),
// and only the subpath it took draws after it.
#[trial]
fn a_marquee_around_hidden_anchors_selects_them() {
    let (path, rect) = (path_four(), rectangle_one());
    let mut h = harness(document());
    h.update(|st| st.selection = per_subpath(sel(1, &[])));
    let (start, end) = (h.screen(p(275.0, 265.0)), h.screen(p(170.0, 150.0)));
    h.drag(start, end - start);
    assert_eq!(h.state.borrow().selection, per_subpath(sel(1, &[(3, 0), (3, 1), (3, 2), (3, 3)])), "the marquee takes D's hidden anchors");
    assert_eq!(anchors_painted(&mut h, &anchors_of(&path, 3)), anchors_of(&path, 3), "the subpath it took now draws");
    let hidden: Vec<Point> = (0..3).flat_map(|subpath| anchors_of(&path, subpath)).chain(every_anchor(&rect)).collect();
    assert_eq!(anchors_painted(&mut h, &hidden), Vec::new(), "and every other subpath still draws none");
}

// The keys follow the anchors that draw, and select-all keeps its rule: End stays on A, never B, and ⌘A still takes
// every anchor of Path 1 while Rectangle 1 draws none.
#[trial]
fn the_page_keys_walk_only_the_anchors_that_draw_and_cmd_a_takes_the_whole_path() {
    let (path, rect) = (path_four(), rectangle_one());
    let mut h = harness(document());
    h.update(|st| st.selection = per_subpath(sel(1, &[(0, 1)])));
    h.fixture
        .key(egui::Key::Tab, egui::Modifiers::NONE)
        .key(egui::Key::Tab, egui::Modifiers::NONE)
        .key(egui::Key::End, egui::Modifiers::NONE)
        .settle();
    assert_eq!(h.state.borrow().selection, per_subpath(sel(1, &[(0, 3)])), "End stays on the subpath that draws");
    h.fixture.key(egui::Key::A, egui::Modifiers::COMMAND).settle();
    {
        let st = h.state.borrow();
        let all: Vec<(usize, usize)> = path.knot_refs().map(|knot| (knot.subpath, knot.knot)).collect();
        assert_eq!(st.selection, per_subpath(sel(1, &all)), "⌘A still selects every anchor of Path 1");
    }
    let all = every_anchor(&path);
    assert_eq!(anchors_painted(&mut h, &all), all, "and every anchor of Path 1 draws once each is selected");
    assert_eq!(anchors_painted(&mut h, &every_anchor(&rect)), Vec::new(), "Rectangle 1 keeps drawing none");
}

// A host that never asks for the rule keeps every answer `shows` gave before: the edited path's subpaths unless a
// `shown` list narrows them, and every other path's anchors all. (Guard test: it passes with and without the rule.)
#[trial]
fn a_host_that_does_not_ask_for_the_rule_draws_every_anchor_as_before() {
    let (path, rect) = (path_four(), rectangle_one());
    let mut h = harness(document());
    h.update(|st| st.selection = sel(1, &[]));
    let all: Vec<Point> = every_anchor(&path).into_iter().chain(every_anchor(&rect)).collect();
    assert_eq!(anchors_painted(&mut h, &all), all, "the targeted path and the path next to it draw all their anchors");
    h.update(|st| st.selection = PathSelection::new(Some(1), Vec::new(), None).shown(Some(vec![0])));
    let hidden: Vec<Point> = (1..4).flat_map(|subpath| anchors_of(&path, subpath)).collect();
    assert_eq!(anchors_painted(&mut h, &hidden), Vec::new(), "the shown list narrows the targeted path");
    assert_eq!(anchors_painted(&mut h, &every_anchor(&rect)), every_anchor(&rect), "and never the other path");
}

// With the rule, a path the selection only lists anchors for draws those subpaths and no other: the anchors `others`
// names for a path bring that subpath's anchors with them.
#[trial]
fn an_anchor_listed_for_another_path_draws_its_subpath_under_the_rule() {
    let (path, other) = (path_four(), path_b());
    let mut h = harness(vec![path.clone(), other.clone()]);
    h.update(|st| st.selection = per_subpath(sel(1, &[(0, 0)])).also(2, vec![KnotRef::new(1, 0)]));
    assert_eq!(anchors_painted(&mut h, &anchors_of(&other, 1)), anchors_of(&other, 1), "the listed subpath of the other path draws");
    let hidden: Vec<Point> = (1..4).flat_map(|subpath| anchors_of(&path, subpath)).chain(anchors_of(&other, 0)).collect();
    assert_eq!(anchors_painted(&mut h, &hidden), Vec::new(), "every unlisted subpath draws none");
    assert_eq!(anchors_painted(&mut h, &anchors_of(&path, 0)), anchors_of(&path, 0), "the edited path's selected subpath draws");
}

// An anchor the rule hides behaves as a `shown` list hides one today: no keyboard stop and no AccessKit object, while
// a host without the rule keeps both.
#[trial]
fn an_anchor_the_rule_hides_takes_no_accessibility_object() {
    let mut h = harness(document());
    h.update(|st| st.selection = per_subpath(sel(1, &[(0, 0)])));
    assert!(h.fixture.by_label("Anchor 2 of 12").is_some(), "A's second anchor draws and is named");
    assert!(h.fixture.by_label("Anchor 5 of 12").is_none(), "B's first anchor draws nothing and names nothing");
    assert!(h.fixture.by_label("Anchor 1 of 4").is_none(), "and Rectangle 1 names nothing while it draws none");
    h.update(|st| st.selection = sel(1, &[(0, 0)]));
    assert!(h.fixture.by_label("Anchor 5 of 12").is_some(), "without the rule B's anchor keeps its object");
    assert!(h.fixture.by_label("Anchor 1 of 4").is_some(), "and so does Rectangle 1's first corner");
}

// Delete Anchor under the rule: a click on an anchor that draws nothing still hits it, selects it and shows only its
// subpath, and the selection it reports keeps the rule (#12769 with #13218).
#[trial]
fn a_delete_anchor_click_on_an_undrawn_anchor_shows_its_subpath_and_keeps_the_rule() {
    let path = path_four();
    let mut h = harness(document());
    h.update(|st| (st.tool, st.selection) = (BezierTool::DeleteAnchor, per_subpath(sel(1, &[]))));
    let at = h.screen(p(220.0, 60.0));
    h.press_at(at);
    h.release_at(at);
    {
        let st = h.state.borrow();
        assert_eq!(st.deletes, [], "nothing is deleted on the first click");
        assert_eq!(st.selection, per_subpath(sel(1, &[(1, 0)])).shown(Some(vec![1])), "the anchor is selected and only its subpath shows");
    }
    assert_eq!(anchors_painted(&mut h, &anchors_of(&path, 1)), anchors_of(&path, 1), "and that subpath draws");
    h.press_at(at);
    h.release_at(at);
    assert_eq!(h.state.borrow().deletes, [AnchorDelete::new(1, vec![KnotRef::new(1, 0)], false)], "the next click deletes");
}

// `shows` under the rule: a selected anchor or the selected segment names the subpath on the edited path, `others`
// names it on another path, and a `shown` list still narrows it; `has_anchor` and `selected_len` answer as before.
#[trial]
fn shows_names_the_subpaths_that_have_a_selection_under_the_rule() {
    let anchored = per_subpath(sel(1, &[(0, 1)]));
    for (path, subpath, want) in [(1, 0, true), (1, 1, false), (1, 2, false), (1, 3, false), (2, 0, false)] {
        assert_eq!(anchored.shows(path, subpath), want, "anchor in Path 1 subpath 0: path {path} subpath {subpath}");
    }
    let segment = per_subpath(PathSelection::new(Some(1), Vec::new(), Some(KnotRef::new(2, 0))));
    assert!(segment.shows(1, 2) && !segment.shows(1, 0), "the clicked segment's subpath shows, no other");
    assert!(!segment.shows(2, 0), "and a path the selection does not edit shows none of it");
    let listed = per_subpath(sel(1, &[(0, 0)]).also(2, vec![KnotRef::new(1, 0)]));
    assert!(listed.shows(2, 1) && !listed.shows(2, 0), "another path shows only the subpath `others` names");
    let narrowed = per_subpath(sel(1, &[(0, 0)])).shown(Some(vec![1]));
    assert!(!narrowed.shows(1, 0), "a `shown` list that leaves a subpath out still hides it under the rule");
    assert!(anchored.has_anchor(1, KnotRef::new(0, 1)) && !anchored.has_anchor(2, KnotRef::new(0, 1)), "has_anchor unchanged");
    assert_eq!(listed.selected_len(), 2, "selected_len unchanged");
    let host = sel(1, &[(0, 1)]);
    assert!(host.shows(1, 0) && host.shows(1, 1) && host.shows(2, 0), "the default rule keeps today's answer");
    assert!(!host.shown(Some(vec![0])).shows(1, 1), "and its `shown` list narrows the edited path only");
}

// The `shown` list narrows the path the selection edits only: a selected anchor another path names in `others` still
// draws its subpath, even when the edited path's `shown` list leaves that subpath out (review: the `Selected` arm of
// `shows` must not gate other paths with the edited path's list).
#[trial]
fn the_shown_list_of_the_edited_path_does_not_gate_a_selected_anchor_of_another_path() {
    let cross = per_subpath(sel(1, &[(0, 0)]).shown(Some(vec![0])).also(2, vec![KnotRef::new(1, 0)]));
    assert!(cross.shows(2, 1), "the other path's selected subpath draws");
    assert!(!cross.shows(2, 0), "and its unlisted subpath draws none");
    assert!(cross.shows(1, 0), "the edited path's selected subpath draws");
    assert!(!cross.shows(1, 1), "the shown list still narrows the edited path");
}

// ---- opt-in Direct Selection subpath and constrained-segment gestures ----

fn constraint_curve() -> EditPath {
    // The measured S curve, translated into the fixture's canvas.
    ops_path(EditSubpath::new(
        vec![Knot::new(p(50.0, 150.0), p(-50.0, 250.0), p(150.0, 50.0), true), Knot::new(p(350.0, 150.0), p(250.0, 250.0), p(450.0, 50.0), true)],
        false,
    ))
}

fn constraint_circle() -> EditPath {
    ops_path(EditSubpath::new(
        vec![
            Knot::new(p(130.0, 70.0), p(85.82, 70.0), p(174.18, 70.0), true),
            Knot::new(p(210.0, 150.0), p(210.0, 105.82), p(210.0, 194.18), true),
            Knot::new(p(130.0, 230.0), p(174.18, 230.0), p(85.82, 230.0), true),
            Knot::new(p(50.0, 150.0), p(50.0, 194.18), p(50.0, 105.82), true),
        ],
        true,
    ))
}

fn assert_facing_handles_only(before: &EditPath, after: &EditPath, segment: usize) {
    let sp = &before.subpaths[0];
    let (a, b) = sp.segment_ends(segment).unwrap();
    for (i, (old, new)) in sp.knots.iter().zip(&after.subpaths[0].knots).enumerate() {
        assert_eq!(old.anchor, new.anchor);
        assert_eq!(old.smooth, new.smooth);
        if i != a {
            assert_eq!(old.out_ctrl, new.out_ctrl);
        }
        if i != b {
            assert_eq!(old.in_ctrl, new.in_ctrl);
        }
    }
    assert_eq!(before.subpaths[0].closed, after.subpaths[0].closed);
}

#[trial]
fn move_subpath_moves_every_handle_and_only_the_requested_subpath() {
    let mut before = path_b();
    before.subpaths[0].knots[0] = Knot::smooth(p(60.0, 200.0), p(75.0, 180.0));
    let by = Vec2::new(25.0, -30.0);
    for subpath in [0, 1] {
        let mut after = before.clone();
        assert!(PathEdit::move_subpath(2, subpath, by).apply(&mut after));
        for (s, (old, new)) in before.subpaths.iter().zip(&after.subpaths).enumerate() {
            assert_eq!(old.closed, new.closed);
            for (a, b) in old.knots.iter().zip(&new.knots) {
                let delta = if s == subpath { by } else { Vec2::ZERO };
                assert_eq!(b.anchor, a.anchor + delta);
                assert_eq!(b.in_ctrl, a.in_ctrl + delta);
                assert_eq!(b.out_ctrl, a.out_ctrl + delta);
                assert_eq!(b.smooth, a.smooth);
            }
        }
    }
    for edit in [
        PathEdit::move_subpath(3, 0, by),
        PathEdit::move_subpath(2, 2, by),
        PathEdit::move_subpath(2, 0, Vec2::ZERO),
        PathEdit::move_subpath(2, 0, Vec2::new(f64::INFINITY, 0.0)),
    ] {
        let mut after = before.clone();
        assert!(!edit.apply(&mut after));
        assert_eq!(after, before);
    }
}

#[trial]
fn constrained_bend_matches_the_measured_curve_and_circle_handle_lengths() {
    for (before, segment, by, out, into) in [
        (constraint_curve(), 0, Vec2::new(0.0, -50.0), p(177.5, 22.5), p(270.9, 229.1)),
        (constraint_circle(), 0, Vec2::new(20.0, -20.0), p(227.5, 70.0), p(210.0, 52.5)),
    ] {
        let mut after = before.clone();
        assert!(PathEdit::bend_segment_constrained(7, kr(segment), 0.5, by).apply(&mut after));
        assert!(after.subpaths[0].knots[0].out_ctrl.distance(out) <= 1.0);
        assert!(after.subpaths[0].knots[1].in_ctrl.distance(into) <= 1.0);
        assert_facing_handles_only(&before, &after, segment);
    }
    // The closing segment wraps to knot zero and still leaves the opposite handles alone.
    let before = constraint_circle();
    let mut after = before.clone();
    assert!(PathEdit::bend_segment_constrained(7, kr(3), 0.5, Vec2::new(-20.0, -20.0)).apply(&mut after));
    assert_facing_handles_only(&before, &after, 3);
}

/// Handles measured in the reference application (storytold/photocraft#13214), from anchors (400,450) and (700,450).
#[trial]
fn constrained_bend_matches_the_reference_at_every_handle_angle() {
    let curve = |out: Point, into: Point| {
        let (a, b) = (p(400.0, 450.0), p(700.0, 450.0));
        let knots = vec![Knot::new(a, a, out, true), Knot::new(b, into, b, true)];
        ops_path(EditSubpath::new(knots, false))
    };
    for (what, from, by, to) in [
        ("almost parallel", [p(500.0, 350.0), p(600.0, 551.0)], Vec2::new(0.0, -50.0), [p(527.5, 322.5), p(621.0, 529.8)]),
        ("19.8 degrees", [p(499.0, 351.0), p(640.4, 576.7)], Vec2::new(0.0, -50.0), [p(526.5, 323.5), p(658.6, 537.9)]),
        ("21 degrees", [p(499.0, 351.0), p(643.1, 577.9)], Vec2::new(0.0, -50.0), [p(392.0, 458.0), p(750.1, 337.6)]),
        ("an arch", [p(480.0, 370.0), p(620.0, 370.0)], Vec2::new(0.0, -50.0), [p(546.7, 303.3), p(553.3, 303.3)]),
        ("parallel, through the anchor", [p(500.0, 350.0), p(600.0, 550.0)], Vec2::new(-150.0, 60.0), [p(354.7, 495.3), p(490.1, 659.9)]),
        ("at an angle, through the anchor", [p(420.0, 350.0), p(680.0, 350.0)], Vec2::new(30.0, 0.0), [p(460.0, 150.0), p(720.0, 550.0)]),
        ("one retracted", [p(400.0, 450.0), p(620.0, 370.0)], Vec2::new(0.0, -50.0), [p(400.0, 450.0), p(592.1, 342.1)]),
    ] {
        for t in [0.02, 0.5] {
            let mut after = curve(from[0], from[1]);
            assert!(PathEdit::bend_segment_constrained(7, kr(0), t, by).apply(&mut after));
            let knots = &after.subpaths[0].knots;
            assert!(knots[0].out_ctrl.distance(to[0]) <= 1.0 && knots[1].in_ctrl.distance(to[1]) <= 1.0, "{what}, t={t}: {knots:?}");
        }
    }
}

#[trial]
fn a_constrained_drag_of_a_straight_segment_is_the_existing_operation() {
    let line = ops_path(EditSubpath::new(vec![Knot::corner(p(20.0, 20.0)), Knot::corner(p(120.0, 20.0))], false));
    let (mut free, mut constrained) = (line.clone(), line);
    let by = Vec2::new(20.0, -50.0);
    assert!(PathEdit::bend_segment(7, kr(0), 0.5, by).apply(&mut free));
    assert!(PathEdit::bend_segment_constrained(7, kr(0), 0.5, by).apply(&mut constrained));
    assert_eq!(constrained, free);
    assert!(matches!(PathEdit::bend_segment(7, kr(0), 0.5, Vec2::ZERO), PathEdit::BendSegment { constrain: false, .. }));
}

#[trial]
fn constrained_bend_invalid_or_zero_edits_leave_the_path_unchanged() {
    let before = constraint_curve();
    for edit in [
        PathEdit::bend_segment_constrained(8, kr(0), 0.5, Vec2::new(0.0, -50.0)),
        PathEdit::bend_segment_constrained(7, kr(2), 0.5, Vec2::new(0.0, -50.0)),
        PathEdit::bend_segment_constrained(7, KnotRef::new(2, 0), 0.5, Vec2::new(0.0, -50.0)),
        PathEdit::bend_segment_constrained(7, kr(0), 0.5, Vec2::ZERO),
        PathEdit::bend_segment_constrained(7, kr(0), 0.5, Vec2::new(f64::NAN, 0.0)),
        PathEdit::bend_segment_constrained(7, kr(0), 0.5, Vec2::new(f64::MAX, f64::MAX)),
    ] {
        let mut after = before.clone();
        assert!(!edit.apply(&mut after), "{edit:?}");
        assert_eq!(after, before);
    }
    // Nonparallel rays: negative overflow must not become two valid zero-length handles.
    let before = constraint_circle();
    let mut after = before.clone();
    assert!(!PathEdit::bend_segment_constrained(7, kr(0), 0.5, Vec2::new(-f64::MAX, f64::MAX)).apply(&mut after));
    assert_eq!(after, before);
}

fn assert_one_commit(st: &State) {
    assert_eq!(st.seen.iter().filter(|e| **e == Seen::Begin).count(), 1, "{:?}", st.seen);
    assert_eq!(st.seen.iter().filter(|e| **e == Seen::Commit).count(), 1, "{:?}", st.seen);
    assert!(!st.seen.contains(&Seen::Set) && !st.seen.contains(&Seen::Cancel), "{:?}", st.seen);
}

#[trial]
fn command_only_selects_and_drags_the_pressed_subpath_when_opted_in() {
    for (point, subpath) in [(p(60.0, 200.0), 0), (p(100.0, 200.0), 0), (p(200.0, 220.0), 1), (p(230.0, 240.0), 1)] {
        let before = vec![path_a(), path_b().command_selects_subpath(true)];
        let mut h = harness(before.clone());
        h.update(|st| st.selection = sel(1, &[(0, 1)]));
        h.fixture.hold(egui::Modifiers::COMMAND);
        let at = h.screen(point);
        h.press_at(at);
        let want: Vec<_> = (0..before[1].subpaths[subpath].knots.len()).map(|k| (subpath, k)).collect();
        assert_eq!(h.state.borrow().selection, sel(2, &want));
        assert_eq!(h.state.borrow().paths, before, "a press only selects");
        assert!(h.state.borrow().seen.is_empty(), "selection must not create history");
        h.move_to(at + vec2(20.0, -10.0));
        // The press owns this target even after the temporary command key is released.
        h.fixture.hold(egui::Modifiers::NONE);
        h.move_to(at + vec2(40.0, -20.0));
        let preview = h.state.borrow().paths.clone();
        let receipt = h.last_change().expect("a preview receipt");
        assert!(matches!(&receipt, PathEdit::MoveSubpath { path: 2, subpath: s, .. } if *s == subpath));
        let mut applied = before.clone();
        assert!(receipt.apply_all(&mut applied));
        assert_eq!(preview, applied);
        h.release_at(at + vec2(40.0, -20.0));
        let st = h.state.borrow();
        assert_eq!(st.paths, preview, "release commits the actual preview");
        assert_eq!(st.paths[0], before[0]);
        assert_eq!(st.paths[1].subpaths[1 - subpath], before[1].subpaths[1 - subpath]);
        assert_one_commit(&st);
    }
}

#[trial]
fn command_subpath_click_is_temporary_and_does_not_edit() {
    let before = path_b().command_selects_subpath(true);
    let mut h = harness(vec![before.clone()]);
    h.fixture.hold(egui::Modifiers::COMMAND);
    let at = h.screen(p(100.0, 200.0));
    h.press_at(at);
    h.release_at(at);
    assert_eq!(h.state.borrow().selection, sel(2, &[(0, 0), (0, 1), (0, 2), (0, 3)]));
    assert_eq!(h.state.borrow().paths, vec![before]);
    assert!(h.state.borrow().seen.is_empty());
    h.fixture.hold(egui::Modifiers::NONE);
    let on_line = h.screen(p(230.0, 240.0));
    h.drag(on_line, vec2(20.0, -20.0));
    assert!(matches!(h.last_change(), Some(PathEdit::BendSegment { .. })), "the next unmodified press uses ordinary Direct Selection");
}

#[trial]
fn command_subpath_policy_preserves_modified_handle_and_empty_canvas_routes() {
    let run = |on: bool, mods, point, selection: PathSelection| {
        let mut h = harness(vec![path_a().command_selects_subpath(on), path_b().command_selects_subpath(on)]);
        h.update(|st| st.selection = selection);
        h.fixture.hold(mods);
        let at = h.screen(point);
        h.drag(at, vec2(25.0, -20.0));
        let st = h.state.borrow();
        (st.paths.iter().map(|p| p.subpaths.clone()).collect::<Vec<_>>(), st.selection.clone(), h.last_change())
    };
    for mods in [egui::Modifiers::COMMAND | egui::Modifiers::ALT, egui::Modifiers::COMMAND | egui::Modifiers::SHIFT] {
        for point in [p(60.0, 200.0), p(100.0, 200.0)] {
            assert_eq!(run(false, mods, point, PathSelection::default()), run(true, mods, point, PathSelection::default()));
        }
    }
    for point in [p(290.0, 100.0), p(380.0, 300.0)] {
        assert_eq!(run(false, egui::Modifiers::COMMAND, point, sel(1, &[(0, 2)])), run(true, egui::Modifiers::COMMAND, point, sel(1, &[(0, 2)])));
    }
    // Constructor defaults retain the existing command-only anchor move.
    let mut h = harness(vec![path_b()]);
    h.fixture.hold(egui::Modifiers::COMMAND);
    let at = h.screen(p(60.0, 200.0));
    h.drag(at, vec2(25.0, -20.0));
    assert!(matches!(h.last_change(), Some(PathEdit::MoveAnchors { anchors, .. }) if anchors == vec![kr(0)]));
}

#[trial]
fn constrained_overlay_preview_and_commit_match_the_measured_geometry() {
    for (before, by, out, into) in [
        (constraint_curve(), vec2(0.0, -50.0), p(177.5, 22.5), p(270.9, 229.1)),
        (constraint_circle(), vec2(20.0, -20.0), p(227.5, 70.0), p(210.0, 52.5)),
    ] {
        let on = before.subpaths[0].segment(0).unwrap().eval(0.5);
        let mut h = harness(vec![before.clone()]);
        h.update(|st| st.constrain = true);
        let at = h.screen(on);
        h.press_at(at);
        h.move_to(at + by * 0.5);
        h.move_to(at + by);
        let preview = h.state.borrow().paths.clone();
        let receipt = h.last_change().expect("the actual shown preview");
        assert!(matches!(&receipt, PathEdit::BendSegment { constrain: true, .. }));
        let mut applied = vec![before.clone()];
        assert!(receipt.apply_all(&mut applied));
        assert_eq!(preview, applied);
        assert!(preview[0].subpaths[0].knots[0].out_ctrl.distance(out) <= 1.0);
        assert!(preview[0].subpaths[0].knots[1].in_ctrl.distance(into) <= 1.0);
        assert_facing_handles_only(&before, &preview[0], 0);
        h.release_at(at + by);
        let st = h.state.borrow();
        assert_eq!(st.paths, preview);
        assert_one_commit(&st);
    }
}

#[trial]
fn constrained_overlay_latches_the_option_at_press_and_preserves_modifier_fallbacks() {
    for initial in [false, true] {
        let before = constraint_curve();
        let on = before.subpaths[0].segment(0).unwrap().eval(0.5);
        let mut h = harness(vec![before]);
        h.update(|st| st.constrain = initial);
        let at = h.screen(on);
        h.press_at(at);
        h.move_to(at + vec2(0.0, -25.0));
        h.update(|st| st.constrain = !initial);
        h.move_to(at + vec2(0.0, -50.0));
        assert!(matches!(h.last_change(), Some(PathEdit::BendSegment { constrain, .. }) if constrain == initial));
        let preview = h.state.borrow().paths.clone();
        h.release_at(at + vec2(0.0, -50.0));
        assert_eq!(h.state.borrow().paths, preview);
    }
    let run = |enabled, mods| {
        let before = constraint_curve();
        let on = before.subpaths[0].segment(0).unwrap().eval(0.5);
        let mut h = harness(vec![before]);
        h.update(|st| st.constrain = enabled);
        h.fixture.hold(mods);
        let at = h.screen(on);
        h.drag(at, vec2(20.0, -50.0));
        let paths = h.state.borrow().paths.clone();
        (paths, h.last_change())
    };
    for mods in [egui::Modifiers::SHIFT, egui::Modifiers::ALT, egui::Modifiers::COMMAND] {
        assert_eq!(run(true, mods), run(false, mods));
    }
    // A modifier added during an eligible press falls back without retargeting the press.
    let before = constraint_curve();
    let on = before.subpaths[0].segment(0).unwrap().eval(0.5);
    let mut h = harness(vec![before.clone()]);
    h.update(|st| st.constrain = true);
    let at = h.screen(on);
    h.press_at(at);
    h.move_to(at + vec2(0.0, -25.0));
    h.fixture.hold(egui::Modifiers::SHIFT);
    h.move_to(at + vec2(0.0, -50.0));
    assert!(matches!(h.last_change(), Some(PathEdit::BendSegment { constrain: false, .. })));
    let preview = h.state.borrow().paths.clone();
    h.release_at(at + vec2(0.0, -50.0));
    assert_eq!(h.state.borrow().paths, preview);
    let mut free = before;
    assert!(PathEdit::bend_segment(7, kr(0), 0.5, Vec2::new(0.0, -50.0)).apply(&mut free));
    assert!(free.subpaths[0].knots[0].out_ctrl.distance(preview[0].subpaths[0].knots[0].out_ctrl) < 1.0);
}

#[trial]
fn opt_in_path_gestures_cancel_back_to_their_original_geometry() {
    for constrained in [false, true] {
        let before = if constrained { constraint_curve() } else { path_b().command_selects_subpath(true) };
        let on = if constrained { before.subpaths[0].segment(0).unwrap().eval(0.5) } else { p(100.0, 200.0) };
        let mut h = harness(vec![before.clone()]);
        h.update(|st| st.constrain = constrained);
        if !constrained {
            h.fixture.hold(egui::Modifiers::COMMAND);
        }
        let at = h.screen(on);
        h.press_at(at);
        h.move_to(at + vec2(20.0, -30.0));
        assert_ne!(h.state.borrow().paths, vec![before.clone()]);
        h.fixture.key(egui::Key::Escape, egui::Modifiers::NONE).settle();
        h.release_at(at + vec2(20.0, -30.0));
        let st = h.state.borrow();
        assert_eq!(st.paths, vec![before]);
        assert!(st.seen.contains(&Seen::Cancel), "{:?}", st.seen);
        assert!(!st.seen.contains(&Seen::Commit), "{:?}", st.seen);
    }
}

#[trial]
fn constrained_option_does_not_change_other_tools_or_direct_handle_drags() {
    let run = |enabled, tool, point, selection: PathSelection| {
        let mut h = harness(vec![path_a().command_selects_subpath(true)]);
        h.update(|st| {
            st.constrain = enabled;
            st.tool = tool;
            st.selection = selection;
        });
        let at = h.screen(point);
        h.drag(at, vec2(20.0, -30.0));
        let paths = h.state.borrow().paths.clone();
        (paths, h.last_change())
    };
    for (tool, point, selection) in [
        (BezierTool::Convert, p(110.0, 60.0), PathSelection::default()),
        (BezierTool::AddAnchor, p(110.0, 60.0), PathSelection::default()),
        (BezierTool::Direct, p(290.0, 100.0), sel(1, &[(0, 2)])),
    ] {
        assert_eq!(run(true, tool, point, selection.clone()), run(false, tool, point, selection));
    }
}

// Add Anchor owns one drag while Space temporarily translates the new anchor and its handles. Letting Space go
// resumes pulling the handles from that translated anchor; the canvas never takes this owned drag to pan.
#[trial]
fn space_moves_the_pulled_anchor_then_release_resumes_its_handles() {
    let space_key = |pressed| egui::Event::Key {
        key: egui::Key::Space,
        physical_key: Some(egui::Key::Space),
        pressed,
        repeat: false,
        modifiers: egui::Modifiers::NONE,
    };
    let close = |a: Vec2, b: Vec2| (a - b).hypot() < 1e-6;
    let mut h = harness_with(vec![path_a(), path_b()], true);
    h.update(|st| {
        st.tool = BezierTool::AddAnchor;
        st.canvas_tool = Some(PathTool::AddAnchor);
        st.momentary = Some(Momentary::new(NavigationOptions::default()));
    });
    let at = h.screen(p(110.0, 60.0));
    let pulled_at = at + vec2(0.0, 60.0);
    h.press_at(at);
    h.move_to(at + vec2(0.0, 30.0));
    h.move_to(pulled_at);
    let (pulled, view) = {
        let st = h.state.borrow();
        assert_eq!(st.paths[0].subpaths[0].knots.len(), 5);
        assert_eq!(st.selection, sel(1, &[(0, 1)]));
        let knot = st.paths[0].subpaths[0].knots[1];
        assert!(knot.anchor.distance(p(110.0, 60.0)) < 1e-3);
        assert!(close(knot.out_ctrl - knot.anchor, Vec2::new(0.0, 60.0)) && knot.smooth);
        (knot, st.view.expect("the canvas showed"))
    };

    h.fixture.frame(vec![space_key(true)]);
    {
        let st = h.state.borrow();
        assert_eq!(st.paths[0].subpaths[0].knots[1], pulled, "Space down alone must not jump the anchor or handles");
    }
    let moved_at = pulled_at + vec2(30.0, 20.0);
    h.move_to(pulled_at + vec2(15.0, 10.0));
    h.move_to(moved_at);
    let moved = {
        let st = h.state.borrow();
        let knot = st.paths[0].subpaths[0].knots[1];
        let by = Vec2::new(30.0, 20.0);
        assert!(close(knot.anchor - pulled.anchor, by), "the held key moves the new anchor with the pointer: {knot:?}");
        assert!(
            close(knot.out_ctrl - pulled.out_ctrl, by) && close(knot.in_ctrl - pulled.in_ctrl, by),
            "both handles travel with the anchor: {knot:?}"
        );
        assert!(knot.smooth);
        assert_eq!(st.view.expect("the canvas showed").center, view.center, "an overlay-owned drag must not turn into a pan");
        assert_eq!(st.paths[0].subpaths[0].knots.len(), 5, "Space adds no second knot");
        assert_eq!(st.selection, sel(1, &[(0, 1)]));
        assert_eq!(st.seen.iter().filter(|s| **s == Seen::Begin).count(), 1);
        assert!(!st.seen.contains(&Seen::Commit) && !st.seen.contains(&Seen::Cancel));
        knot
    };

    h.fixture.frame(vec![space_key(false)]);
    assert_eq!(h.state.borrow().paths[0].subpaths[0].knots[1], moved, "Space up alone preserves the current geometry");
    let end = moved_at + vec2(20.0, 10.0);
    h.move_to(moved_at + vec2(10.0, 5.0));
    h.move_to(end);
    {
        let st = h.state.borrow();
        let knot = st.paths[0].subpaths[0].knots[1];
        assert!(knot.anchor.distance(moved.anchor) < 1e-6, "released Space leaves the translated anchor in place");
        assert!(knot.out_ctrl.distance(view.to_doc(end)) < 1e-6, "the handle follows the pointer again");
        assert!(close(knot.in_ctrl - knot.anchor, -(knot.out_ctrl - knot.anchor)) && knot.smooth);
        assert!(!close(knot.out_ctrl - knot.anchor, moved.out_ctrl - moved.anchor), "pulling resumes rather than freezing the handles");
        assert_eq!(st.view.expect("the canvas showed").center, view.center);
    }
    h.release_at(end);
    let st = h.state.borrow();
    assert_eq!(st.paths[0].subpaths[0].knots.len(), 5);
    assert_eq!(st.selection, sel(1, &[(0, 1)]));
    assert_eq!(st.seen.iter().filter(|s| **s == Seen::Begin).count(), 1);
    assert_eq!(st.seen.iter().filter(|s| **s == Seen::Commit).count(), 1);
    assert_eq!((st.seen.first(), st.seen.last()), (Some(&Seen::Begin), Some(&Seen::Commit)));
    assert!(!st.seen.contains(&Seen::Cancel) && !st.seen.contains(&Seen::Set));
    assert!(st.inserts.is_empty(), "this drag is not an Insert-key report");
    drop(st);

    space_before_the_first_movement_translates_from_the_press(space_key);
    space_release_preserves_raw_geometry_until_constraints_change(space_key);
    space_release_applies_only_an_alt_modifier_still_held(space_key);
}

fn space_before_the_first_movement_translates_from_the_press(space_key: fn(bool) -> egui::Event) {
    // Space after the press but before the first movement translates from the press, not from a first pulled handle.
    let mut h = harness_with(vec![path_a(), path_b()], true);
    h.update(|st| {
        st.tool = BezierTool::AddAnchor;
        st.canvas_tool = Some(PathTool::AddAnchor);
        st.momentary = Some(Momentary::new(NavigationOptions::default()));
    });
    let at = h.screen(p(110.0, 60.0));
    let to = at + vec2(30.0, 20.0);
    h.press_at(at);
    h.fixture.frame(vec![space_key(true)]);
    h.move_to(to);
    let translated = h.state.borrow().paths[0].subpaths[0].knots[1];
    assert!(translated.anchor.distance(p(140.0, 80.0)) < 1e-3, "the first Space move includes all travel from the press: {translated:?}");
    assert!(near(translated.in_ctrl, translated.anchor) && near(translated.out_ctrl, translated.anchor));
    h.fixture.frame(vec![space_key(false)]).frame(Vec::new());
    assert_eq!(h.state.borrow().paths[0].subpaths[0].knots[1], translated);
    let end = to + vec2(20.0, 10.0);
    h.move_to(end);
    let resumed = h.state.borrow().paths[0].subpaths[0].knots[1];
    assert!(near(resumed.anchor, translated.anchor) && resumed.out_ctrl.distance(h.state.borrow().view.unwrap().to_doc(end)) < 1e-6);
    h.release_at(end);
    assert_eq!(h.state.borrow().seen.iter().filter(|s| **s == Seen::Begin).count(), 1);
    assert_eq!(h.state.borrow().seen.iter().filter(|s| **s == Seen::Commit).count(), 1);
}

fn space_release_preserves_raw_geometry_until_constraints_change(space_key: fn(bool) -> egui::Event) {
    // A real canvas Snap would pull x=160 to the guide at x=165. Space keeps raw translation; release alone must
    // not apply that snap, including later stationary passes. Moving or changing Shift/Alt still reads constraints.
    let mut targets = SnapTargets::new();
    targets.add(SnapTarget::new(craft_behavior::Axis::Y, 165.0, SnapKind::Guide));
    let mut h = harness_with(vec![path_a(), path_b()], true);
    h.update(|st| {
        st.tool = BezierTool::AddAnchor;
        st.canvas_tool = Some(PathTool::AddAnchor);
        st.momentary = Some(Momentary::new(NavigationOptions::default()));
        st.snap = Some(Snap::new(std::sync::Arc::new(targets), SnapOptions::default()));
    });
    let at = h.screen(p(110.0, 60.0));
    let pulled_at = at + vec2(20.0, 60.0);
    h.press_at(at);
    h.move_to(at + vec2(10.0, 30.0));
    h.move_to(pulled_at);
    let pulled = h.state.borrow().paths[0].subpaths[0].knots[1];
    h.fixture.frame(vec![space_key(true)]);
    let moved_at = pulled_at + vec2(30.0, 20.0);
    h.move_to(moved_at);
    let moved = h.state.borrow().paths[0].subpaths[0].knots[1];
    assert!(near(moved.anchor, pulled.anchor + Vec2::new(30.0, 20.0)));
    assert!(moved.out_ctrl.distance(p(160.0, 140.0)) < 1e-3 && near(moved.in_ctrl, pulled.in_ctrl + Vec2::new(30.0, 20.0)));
    h.fixture.frame(vec![space_key(false)]).frame(Vec::new()).frame(Vec::new());
    h.move_to(moved_at);
    assert_eq!(h.state.borrow().paths[0].subpaths[0].knots[1], moved, "no delayed stationary snap after Space release");
    // Modifier-only frames travel through the real input/press route: no synthetic PathEdit calls.
    h.fixture.hold(egui::Modifiers::SHIFT).frame(Vec::new());
    let locked = h.state.borrow().paths[0].subpaths[0].knots[1];
    assert!(
        near(locked.anchor, moved.anchor) && locked.out_ctrl.distance(p(140.0, 140.0)) < 1e-3,
        "stationary Shift still locks the handle: {locked:?}"
    );
    h.fixture.hold(egui::Modifiers::NONE).frame(Vec::new());
    let snapped = h.state.borrow().paths[0].subpaths[0].knots[1];
    assert!(snapped.out_ctrl.distance(p(165.0, 140.0)) < 1e-3, "releasing Shift reevaluates the actual enabled guide snap: {snapped:?}");
    h.fixture.hold(egui::Modifiers::ALT).frame(Vec::new());
    let alone = h.state.borrow().paths[0].subpaths[0].knots[1];
    assert!(near(alone.in_ctrl, snapped.in_ctrl) && !alone.smooth, "stationary Alt still breaks the handle pair: {alone:?}");
    let end = moved_at + vec2(20.0, 10.0);
    h.move_to(end);
    let resumed = h.state.borrow().paths[0].subpaths[0].knots[1];
    assert!(near(resumed.anchor, moved.anchor) && resumed.out_ctrl.distance(p(180.0, 150.0)) < 1e-3 && near(resumed.in_ctrl, alone.in_ctrl));
    h.fixture.hold(egui::Modifiers::NONE);
    h.release_at(end);
    let st = h.state.borrow();
    assert_eq!(st.paths[0].subpaths[0].knots.len(), 5);
    assert_eq!(st.selection, sel(1, &[(0, 1)]));
    assert_eq!(st.seen.iter().filter(|s| **s == Seen::Begin).count(), 1);
    assert_eq!(st.seen.iter().filter(|s| **s == Seen::Commit).count(), 1);
    assert!(!st.seen.contains(&Seen::Cancel) && !st.seen.contains(&Seen::Set));
}

/// A canvas snap to one vertical line of `kind` at x = `x`.
fn snap_to_x(x: f64, kind: SnapKind) -> Snap {
    let mut targets = SnapTargets::new();
    targets.add(SnapTarget::new(craft_behavior::Axis::Y, x, kind));
    Snap::new(std::sync::Arc::new(targets), SnapOptions::default())
}

/// Where Direct Selection leaves path 1's second anchor (160, 60) after a drag 20 to the right, with a vertical
/// line of `kind` 3 past where the pointer lets go.
fn direct_anchor_drag_beside(kind: SnapKind) -> Point {
    let mut h = two_paths();
    h.update(|st| st.snap = Some(snap_to_x(183.0, kind)));
    h.drag(h.screen(p(160.0, 60.0)), vec2(FAR, 0.0));
    h.state.borrow().paths[0].subpaths[0].knots[1].anchor
}

// photocraft#19821: a Direct Selection anchor drag snaps to guides only. Near a layer's edge it ends where the pointer
// let go; near a guide at the same place it ends on the guide.
#[trial]
fn direct_anchor_drag_snaps_to_a_guide_but_not_a_layer_edge() {
    let raw = p(160.0 + f64::from(FAR), 60.0);
    let by_edge = direct_anchor_drag_beside(SnapKind::LayerEdge);
    assert!(near(by_edge, raw), "a layer edge does not pull the anchor: {by_edge:?}");
    let by_guide = direct_anchor_drag_beside(SnapKind::Guide);
    assert!((by_guide.x - 183.0).abs() < 1e-9 && by_guide.x > raw.x, "the guide pulls the anchor onto it: {by_guide:?}");
}

// photocraft#19821 left handles as they were: a Direct Selection handle drag still snaps to a layer's edge.
#[trial]
fn direct_handle_drag_still_snaps_to_a_layer_edge() {
    let mut h = two_paths();
    h.update(|st| (st.selection, st.snap) = (sel(1, &[(0, 2)]), Some(snap_to_x(313.0, SnapKind::LayerEdge))));
    h.drag(h.screen(p(290.0, 100.0)), vec2(FAR, 0.0));
    let out = h.state.borrow().paths[0].subpaths[0].knots[2].out_ctrl;
    assert!((out.x - 313.0).abs() < 1e-9, "the handle lands on the layer edge, past where the pointer let go: {out:?}");
}

// photocraft#33382: the handles Convert Point pulls out of an anchor, and a shown handle it drags, end where the pointer
// is beside a layer's edge, and on a guide at the same place.
#[trial]
fn convert_point_handles_snap_to_a_guide_but_not_a_layer_edge() {
    let out_beside = |tool, kind, line: f64, press: Point, knot: usize| {
        let mut h = two_paths();
        h.update(|st| (st.tool, st.selection, st.snap) = (tool, sel(1, &[(0, 2)]), Some(snap_to_x(line, kind))));
        h.drag(h.screen(press), vec2(FAR, 0.0));
        h.state.borrow().paths[0].subpaths[0].knots[knot].out_ctrl
    };
    // The anchor (160, 60), then the out handle (290, 100) of the selected anchor.
    let presses = [(p(160.0, 60.0), 1), (p(290.0, 100.0), 2)];
    for (tool, (press, knot)) in [BezierTool::Convert, BezierTool::DirectConvert].into_iter().flat_map(|tool| presses.map(|at| (tool, at))) {
        let raw = press.x + f64::from(FAR);
        let by_edge = out_beside(tool, SnapKind::LayerEdge, raw + 3.0, press, knot);
        assert!(near(by_edge, p(raw, press.y)), "a layer edge does not pull the handle: {by_edge:?}");
        let by_guide = out_beside(tool, SnapKind::Guide, raw + 3.0, press, knot);
        assert!((by_guide.x - raw - 3.0).abs() < 1e-9, "the guide pulls the handle onto it: {by_guide:?}");
    }
}

fn space_release_applies_only_an_alt_modifier_still_held(space_key: fn(bool) -> egui::Event) {
    // Alt held at Space-up breaks the pair, but an Alt tap released entirely during Space must not latch.
    for keep_alt in [true, false] {
        let mut h = harness_with(vec![path_a(), path_b()], true);
        h.update(|st| {
            st.tool = BezierTool::AddAnchor;
            st.canvas_tool = Some(PathTool::AddAnchor);
            st.momentary = Some(Momentary::new(NavigationOptions::default()));
        });
        let at = h.screen(p(110.0, 60.0));
        let pulled_at = at + vec2(0.0, 60.0);
        h.press_at(at);
        h.move_to(at + vec2(0.0, 30.0));
        h.move_to(pulled_at);
        h.fixture.frame(vec![space_key(true)]);
        let moved_at = pulled_at + vec2(30.0, 20.0);
        h.move_to(moved_at);
        let moved = h.state.borrow().paths[0].subpaths[0].knots[1];
        assert!(moved.smooth, "the translated pair starts smooth");
        h.fixture.hold(egui::Modifiers::ALT).frame(Vec::new());
        assert_eq!(h.state.borrow().paths[0].subpaths[0].knots[1], moved, "Space keeps translation priority over Alt");
        if !keep_alt {
            h.fixture.hold(egui::Modifiers::NONE).frame(Vec::new());
        }
        let modifiers = if keep_alt { egui::Modifiers::ALT } else { egui::Modifiers::NONE };
        let space_up = egui::Event::Key { key: egui::Key::Space, physical_key: Some(egui::Key::Space), pressed: false, repeat: false, modifiers };
        h.fixture.frame(vec![space_up]).frame(Vec::new());
        let released = h.state.borrow().paths[0].subpaths[0].knots[1];
        assert_eq!((released.anchor, released.in_ctrl, released.out_ctrl), (moved.anchor, moved.in_ctrl, moved.out_ctrl));
        assert_eq!(released.smooth, !keep_alt, "only Alt still held at Space-up breaks the pair");
        h.release_at(moved_at);
        let st = h.state.borrow();
        assert_eq!(st.paths[0].subpaths[0].knots[1], released, "mouse-up without travel commits the same geometry and smooth state");
        assert_eq!(st.seen.iter().filter(|s| **s == Seen::Begin).count(), 1);
        assert_eq!(st.seen.iter().filter(|s| **s == Seen::Commit).count(), 1);
        assert!(!st.seen.contains(&Seen::Cancel) && !st.seen.contains(&Seen::Set));
    }
}

// Space during Convert Point's drag moves the converted anchor with its handles; letting it go
// resumes pulling the handles from there. With ⌥ at the press the handle that stays travels along too.
#[trial]
fn space_moves_the_converted_anchor_with_its_handles() {
    let key = |pressed| egui::Event::Key {
        key: egui::Key::Space,
        physical_key: Some(egui::Key::Space),
        pressed,
        repeat: false,
        modifiers: egui::Modifiers::NONE,
    };
    for alone in [false, true] {
        let mut h = harness_with(vec![path_a(), path_b()], true);
        h.update(|st| {
            st.tool = BezierTool::Convert;
            st.canvas_tool = Some(PathTool::ConvertPoint);
            st.momentary = Some(Momentary::new(NavigationOptions::default()));
        });
        let at = h.screen(p(140.0, 200.0));
        if alone {
            h.fixture.hold(egui::Modifiers::ALT);
        }
        h.press_at(at);
        h.fixture.hold(egui::Modifiers::NONE);
        h.move_to(at + vec2(50.0, 30.0));
        h.fixture.frame(vec![key(true)]);
        h.move_to(at + vec2(50.0, -10.0));
        let moved = h.state.borrow().paths[1].subpaths[0].knots[1];
        let still = |at: Point| if alone { at } else { Point::new(90.0, 130.0) };
        assert!(near(moved.anchor, p(140.0, 160.0)) && near(moved.out_ctrl, p(190.0, 190.0)), "{moved:?}");
        assert!(near(moved.in_ctrl, still(p(140.0, 160.0))), "{moved:?}");
        h.fixture.frame(vec![key(false)]);
        assert_eq!(h.state.borrow().paths[1].subpaths[0].knots[1], moved, "letting Space go moves nothing");
        let end = at + vec2(60.0, -10.0);
        h.move_to(end);
        h.release_at(end);
        let st = h.state.borrow();
        let k = st.paths[1].subpaths[0].knots[1];
        assert!(near(k.anchor, moved.anchor) && near(k.out_ctrl, p(200.0, 190.0)), "{k:?}");
        assert!(near(k.in_ctrl, if alone { moved.in_ctrl } else { p(80.0, 130.0) }) && k.smooth != alone, "{k:?}");
        assert_eq!(st.seen.iter().filter(|s| **s == Seen::Commit).count(), 1);
    }
    // Space before any handle was pulled: the anchor's own handles travel with it.
    let mut h = harness_with(vec![path_a(), path_b()], true);
    h.update(|st| {
        st.tool = BezierTool::Convert;
        st.canvas_tool = Some(PathTool::ConvertPoint);
        st.momentary = Some(Momentary::new(NavigationOptions::default()));
    });
    let before = h.state.borrow().paths[0].subpaths[0].knots[2];
    let at = h.screen(before.anchor);
    h.press_at(at);
    h.fixture.frame(vec![key(true)]);
    h.move_to(at + vec2(30.0, 20.0));
    h.release_at(at + vec2(30.0, 20.0));
    let k = h.state.borrow().paths[0].subpaths[0].knots[2];
    let by = Vec2::new(30.0, 20.0);
    assert!(near(k.anchor, before.anchor + by) && near(k.out_ctrl, before.out_ctrl + by) && near(k.in_ctrl, before.in_ctrl + by), "{k:?}");
}

// Without an overlay-owned press, the same held key still gives the canvas its ordinary hand drag.
#[trial]
fn space_still_pans_when_add_anchor_has_no_drag() {
    let space_key = |pressed| egui::Event::Key {
        key: egui::Key::Space,
        physical_key: Some(egui::Key::Space),
        pressed,
        repeat: false,
        modifiers: egui::Modifiers::NONE,
    };
    let mut h = harness_with(vec![path_a(), path_b()], true);
    h.update(|st| {
        st.tool = BezierTool::AddAnchor;
        st.canvas_tool = Some(PathTool::AddAnchor);
        st.momentary = Some(Momentary::new(NavigationOptions::default()));
    });
    let (before, paths, selection) = {
        let st = h.state.borrow();
        (st.view.expect("the canvas showed"), st.paths.clone(), st.selection.clone())
    };
    // This empty corner is clear of both paths. Drag toward the document interior, away from the origin clamp.
    let at = before.rect.right_bottom() - vec2(24.0, 24.0);
    h.move_to(at);
    h.fixture.frame(vec![space_key(true)]);
    h.drag(at, vec2(-60.0, -40.0));
    h.fixture.frame(vec![space_key(false)]).settle();
    let st = h.state.borrow();
    let after = st.view.expect("the canvas showed");
    assert!(
        after.center.x > before.center.x && after.center.y > before.center.y && (after.center - before.center).hypot() > 1.0,
        "ordinary Space still pans: {:?} -> {:?}",
        before.center,
        after.center
    );
    assert_eq!(st.paths, paths, "panning does not edit the paths");
    assert_eq!(st.selection, selection);
    assert!(st.changes.is_empty() && st.inserts.is_empty() && st.deletes.is_empty());
    assert!(!st.seen.contains(&Seen::Begin) && !st.seen.contains(&Seen::Commit));
}

// The translated public edit mirrors around the translated anchor and refuses nonfinite resulting geometry
// without partially inserting a knot. The original zero-translation constructor remains covered above.
#[trial]
fn a_translated_pull_mirrors_around_its_anchor_and_refuses_nonfinite_geometry() {
    let straight = || ops_path(EditSubpath::new(vec![Knot::corner(p(0.0, 0.0)), Knot::corner(p(100.0, 0.0))], false));
    let mut path = straight();
    let by = Vec2::new(12.0, 7.0);
    let out = p(80.0, 40.0);
    assert!(PathEdit::pull_anchor_moved(7, kr(0), 0.5, by, out, None).apply(&mut path));
    let knot = path.subpaths[0].knots[1];
    assert!(near(knot.anchor, p(50.0, 0.0) + by) && near(knot.out_ctrl, out) && knot.smooth);
    assert!((knot.in_ctrl - knot.anchor + (knot.out_ctrl - knot.anchor)).hypot() < 1e-6, "the mirror is about the moved anchor: {knot:?}");

    let huge = f64::MAX * 0.75;
    let far_x = f64::MAX * 0.25;
    let far = ops_path(EditSubpath::new(vec![Knot::corner(p(far_x, 0.0)), Knot::corner(p(far_x, 100.0))], false));
    let at = far.subpaths[0].segment(0).unwrap().eval(0.5);
    assert!(at.x.is_finite() && at.y.is_finite(), "the input curve is finite before translation");
    for (why, mut path, by, out) in [
        ("NaN offset", straight(), Vec2::new(f64::NAN, 0.0), p(50.0, 30.0)),
        ("infinite offset", straight(), Vec2::new(0.0, f64::INFINITY), p(50.0, 30.0)),
        ("overflowing anchor", far, Vec2::new(f64::MAX, 0.0), p(0.0, 0.0)),
        ("overflowing mirrored handle", straight(), Vec2::new(huge, 0.0), p(-huge, 0.0)),
    ] {
        let before = path.clone();
        assert!(!PathEdit::pull_anchor_moved(7, kr(0), 0.5, by, out, None).apply(&mut path), "{why}");
        assert_eq!(path, before, "{why}: a refused edit changes nothing");
    }
}

/// The Delete Anchor cursor follows the shown hit and the modifier, through the real canvas overlay.
#[trial]
fn delete_anchor_cursor_matches_the_shown_hit_and_modifiers() {
    use craft_behavior::{Cursor, CursorBadge, CursorIcon, PaintedCursor};
    let mut h = two_paths();
    h.update(|st| {
        st.tool = BezierTool::DeleteAnchor;
        st.canvas_tool = Some(PathTool::DeleteAnchor);
    });
    let at = |h: &mut Harness, point: Point, mods: egui::Modifiers| {
        let screen = h.screen(point);
        h.fixture.hold(mods).frame(vec![pointer::moved(screen)]).frame(Vec::new());
        let cursor = craft_ui::runtime::cursor::current(h.fixture.ctx());
        h.fixture.hold(egui::Modifiers::NONE);
        cursor
    };
    let (anchor, segment, handle, empty) = (p(160.0, 60.0), p(110.0, 60.0), p(230.0, 20.0), p(320.0, 250.0));
    assert!(matches!(
        at(&mut h, anchor, egui::Modifiers::NONE),
        Some(Cursor::Painted(PaintedCursor::Tool { badge: Some(CursorBadge::Subtract), .. }))
    ));
    for point in [segment, handle, empty] {
        assert_eq!(at(&mut h, point, egui::Modifiers::NONE), Some(Cursor::Painted(PaintedCursor::arrow(false))), "{point:?}");
    }
    assert!(matches!(at(&mut h, segment, egui::Modifiers::ALT), Some(Cursor::Painted(PaintedCursor::Tool { badge: Some(CursorBadge::Add), .. }))));
    assert_eq!(at(&mut h, anchor, egui::Modifiers::ALT), Some(Cursor::Painted(PaintedCursor::arrow(true))));
    assert_eq!(at(&mut h, empty, egui::Modifiers::ALT), Some(Cursor::Painted(PaintedCursor::badged(CursorIcon::Default, CursorBadge::Add))));
    for point in [anchor, segment] {
        assert_eq!(at(&mut h, point, egui::Modifiers::COMMAND), Some(Cursor::Painted(PaintedCursor::arrow(false))));
    }
    h.update(|st| st.selection = PathSelection::new(Some(2), Vec::new(), None).shown(Some(vec![0])));
    assert_eq!(
        at(&mut h, p(200.0, 220.0), egui::Modifiers::NONE),
        Some(Cursor::Painted(PaintedCursor::arrow(false))),
        "a hidden anchor is selected before deletion"
    );
    h.update(|st| st.anchors = AnchorsShown::Hidden);
    assert_eq!(
        at(&mut h, anchor, egui::Modifiers::NONE),
        Some(Cursor::Painted(PaintedCursor::arrow(false))),
        "a targeted path with hidden anchors offers no deletion"
    );
    h.update(|st| st.paths.clear());
    for point in [anchor, segment, empty] {
        assert_eq!(at(&mut h, point, egui::Modifiers::NONE), Some(Cursor::Painted(PaintedCursor::arrow(true))), "no path is targeted");
    }
    h.update(|st| st.precise = true);
    assert_eq!(at(&mut h, empty, egui::Modifiers::NONE), Some(Cursor::Painted(PaintedCursor::Crosshair)));
}

// The overlay covers the canvas while ⌘ makes the pens Direct Selection, so off the paths it shows the hollow arrow the
// Pen shows without a path (storytold/photocraft#27211). Over the parts, with ⌥ too and on an open draft nothing changes.
// A host that shows other paths taking no copies (finished Type Paths) says whether a draft is open.
#[trial]
fn command_with_a_pen_shows_the_hollow_arrow_off_the_paths() {
    use craft_behavior::{Cursor, PaintedCursor};
    let command = egui::Modifiers::COMMAND;
    let empty = p(320.0, 250.0);
    let at = |h: &mut Harness, point: Point, mods: egui::Modifiers| {
        let screen = h.screen(point);
        h.fixture.hold(mods).frame(vec![pointer::moved(screen)]).frame(Vec::new());
        let cursor = craft_ui::runtime::cursor::current(h.fixture.ctx());
        h.fixture.hold(egui::Modifiers::NONE);
        cursor
    };
    let hollow = Some(Cursor::Painted(PaintedCursor::arrow(true)));
    for source in [PathTool::Pen, PathTool::Curvature] {
        let mut h = two_paths();
        h.update(|st| st.resolved_from = Some(source));
        assert_eq!(at(&mut h, empty, command), hollow, "{source:?}");
        assert_ne!(at(&mut h, empty, egui::Modifiers::NONE), hollow, "{source:?}: ⌘ released");
        assert_ne!(at(&mut h, empty, command | egui::Modifiers::ALT), hollow, "{source:?}: ⌘⌥");
        for part in [p(160.0, 60.0), p(110.0, 60.0)] {
            assert_ne!(at(&mut h, part, command), hollow, "{source:?}: over {part:?}");
        }
        h.update(|st| st.precise = true);
        assert_eq!(at(&mut h, empty, command), Some(Cursor::Painted(PaintedCursor::Crosshair)), "{source:?}: precise");
        h.update(|st| {
            st.precise = false;
            st.paths.last_mut().expect("two paths").copies = false;
        });
        assert_ne!(at(&mut h, empty, command), hollow, "{source:?}: an open draft");
        h.update(|st| st.drawing = Some(false));
        assert_eq!(at(&mut h, empty, command), hollow, "{source:?}: a finished path that takes no copies");
        h.update(|st| {
            st.drawing = Some(true);
            st.paths.last_mut().expect("two paths").copies = true;
        });
        assert_ne!(at(&mut h, empty, command), hollow, "{source:?}: a draft the host says is open");
    }
}

// The app resolves modifiers before building the overlay: Command/Ctrl edits with Direct, while the selected
// Delete Anchor tool still owns the black-arrow cursor. The older cursor trial kept Delete as the edit tool.
#[trial]
fn resolved_delete_anchor_keeps_its_cursor_without_changing_direct_edits() {
    use craft_behavior::{Cursor, CursorBadge, PaintedCursor};
    let mut h = two_paths();
    h.update(|st| {
        st.resolved_from = Some(PathTool::DeleteAnchor);
        st.canvas_tool = Some(PathTool::DeleteAnchor);
    });
    let at = |h: &mut Harness, point: Point, mods: egui::Modifiers| {
        let screen = h.screen(point);
        h.fixture.hold(mods).frame(vec![pointer::moved(screen)]).frame(Vec::new());
        let cursor = craft_ui::runtime::cursor::current(h.fixture.ctx());
        h.fixture.hold(egui::Modifiers::NONE);
        cursor
    };
    let anchor = p(160.0, 60.0);
    for mods in [
        egui::Modifiers::COMMAND,
        #[cfg(not(target_os = "macos"))]
        egui::Modifiers::CTRL,
        #[cfg(not(target_os = "macos"))]
        egui::Modifiers { ctrl: true, command: true, ..egui::Modifiers::NONE },
    ] {
        for point in [anchor, p(110.0, 60.0), p(320.0, 250.0)] {
            assert_eq!(at(&mut h, point, mods), Some(Cursor::Painted(PaintedCursor::arrow(false))), "{mods:?}, {point:?}");
        }
    }
    // With ⌥ too the edit tool is DirectConvert: Convert Point's cursor over an anchor, Delete Anchor's off it.
    let cmd_alt = egui::Modifiers::COMMAND | egui::Modifiers::ALT;
    for point in [p(110.0, 60.0), p(320.0, 250.0)] {
        assert_eq!(at(&mut h, point, cmd_alt), Some(Cursor::Painted(PaintedCursor::arrow(false))), "{point:?}");
    }
    assert!(matches!(at(&mut h, anchor, cmd_alt), Some(Cursor::Painted(PaintedCursor::Tool { badge: None, .. }))));
    h.update(|st| st.precise = true);
    assert_eq!(at(&mut h, anchor, egui::Modifiers::COMMAND), Some(Cursor::Painted(PaintedCursor::Crosshair)));
    for point in [p(110.0, 60.0), p(320.0, 250.0)] {
        assert_eq!(at(&mut h, point, cmd_alt), Some(Cursor::Painted(PaintedCursor::Crosshair)), "{point:?}");
    }
    h.update(|st| st.precise = false);
    assert!(matches!(
        at(&mut h, anchor, egui::Modifiers::NONE),
        Some(Cursor::Painted(PaintedCursor::Tool { badge: Some(CursorBadge::Subtract), .. }))
    ));

    let before = h.state.borrow().paths.clone();
    let from = h.screen(anchor);
    h.fixture.hold(egui::Modifiers::COMMAND);
    h.drag(from, vec2(20.0, 10.0));
    let st = h.state.borrow();
    assert!(st.deletes.is_empty() && st.inserts.is_empty(), "the cursor hint never performs an anchor-tool edit");
    assert_eq!(st.paths[0].subpaths[0].knots.len(), before[0].subpaths[0].knots.len());
    assert!(near(st.paths[0].subpaths[0].knots[1].anchor, anchor + Vec2::new(20.0, 10.0)), "Command drags the anchor with Direct Selection");
    assert_eq!((st.seen.first(), st.seen.last()), (Some(&Seen::Begin), Some(&Seen::Commit)));
}

// A drag does what its press began, so the keys pressed or released while it runs leave its cursor alone (PhotoCraft
// #27047); the release gives the cursor back to the keys held then.
#[trial]
fn a_drag_keeps_the_cursor_of_its_press_until_the_release() {
    use egui::Modifiers;
    let now = |h: &Harness| craft_ui::runtime::cursor::current(h.fixture.ctx());
    let (none, alt, cmd) = (Modifiers::NONE, Modifiers::ALT, Modifiers::COMMAND);
    let (anchor, handle, segment) = (p(260.0, 60.0), p(290.0, 100.0), p(110.0, 60.0));
    // The tool, the part pressed, the keys at the press and the keys during the drag.
    let cases = [
        (PathTool::AddAnchor, segment, none, alt),
        (PathTool::AddAnchor, segment, none, cmd),
        (PathTool::AddAnchor, segment, alt, none),
        (PathTool::AddAnchor, segment, cmd, none),
        (PathTool::AddAnchor, anchor, none, alt),
        (PathTool::AddAnchor, handle, none, alt),
        (PathTool::DeleteAnchor, segment, none, alt),
        (PathTool::DeleteAnchor, segment, alt, none),
        (PathTool::DeleteAnchor, segment, cmd, none),
        (PathTool::DeleteAnchor, handle, none, alt),
        (PathTool::ConvertPoint, anchor, none, cmd),
        (PathTool::ConvertPoint, anchor, cmd | alt, cmd),
        (PathTool::ConvertPoint, handle, none, cmd),
        (PathTool::DirectSelection, anchor, none, cmd),
        (PathTool::DirectSelection, segment, none, cmd),
    ];
    for (source, part, at_press, during) in cases {
        let case = format!("{source:?} at {part:?}: {at_press:?}, then {during:?}");
        let mut h = two_paths();
        h.update(|st| {
            (st.resolved_from, st.canvas_tool) = (Some(source), Some(source));
            // The handles show for a selected anchor.
            st.selection = if part == segment { PathSelection::default() } else { sel(1, &[(0, 2)]) };
        });
        let from = h.screen(part);
        h.fixture.hold(at_press);
        h.move_to(from);
        h.fixture.frame(Vec::new());
        let hovered = now(&h);
        h.press_at(from);
        h.move_to(from + vec2(FAR, FAR));
        h.fixture.frame(Vec::new());
        assert_eq!(now(&h), hovered, "{case}: the drag starts");
        h.fixture.hold(during);
        h.move_to(from + vec2(FAR, FAR) * 2.0);
        h.fixture.frame(Vec::new());
        assert_eq!(now(&h), hovered, "{case}: the keys change");
        assert_eq!(h.state.borrow().seen.first(), Some(&Seen::Begin), "{case}: a drag runs");
        if hovered.is_some() {
            h.update(|st| st.precise = true);
            assert_eq!(now(&h), Some(craft_behavior::Cursor::Painted(craft_behavior::PaintedCursor::Crosshair)), "{case}: precise cursors");
            h.update(|st| st.precise = false);
        }
        h.release_at(from + vec2(FAR, FAR) * 2.0);
        if matches!(source, PathTool::AddAnchor | PathTool::DeleteAnchor) {
            // A segment of the other path, where the keys change the cursor.
            let beside = h.screen(p(100.0, 200.0));
            let released = [none, alt].map(|keys| {
                h.fixture.hold(keys);
                h.move_to(beside);
                h.fixture.frame(Vec::new());
                now(&h)
            });
            assert_ne!(released[0], released[1], "{case}: the keys choose the cursor again");
        }
        h.fixture.hold(none);
    }
}

#[trial]
fn a_cursor_origin_hint_does_not_change_ordinary_direct_selection() {
    let mut h = two_paths();
    h.update(|st| st.canvas_tool = Some(PathTool::DirectSelection));
    let cursor = |h: &mut Harness| {
        h.move_to(h.screen(p(160.0, 60.0)));
        h.fixture.frame(Vec::new());
        craft_ui::runtime::cursor::current(h.fixture.ctx())
    };
    let ordinary = cursor(&mut h);
    h.update(|st| st.resolved_from = Some(PathTool::DirectSelection));
    assert_eq!(cursor(&mut h), ordinary, "other Direct tools retain their cursor policy");
}

/// The number of stroked lines among `shapes` that `keep` picks, and the farthest any of them reaches past the box of
/// its own points once tessellated, in line widths. SVG's default miter limit of 4 widths keeps it at 2 or less.
pub(crate) fn line_reach(shapes: Vec<egui::Shape>, keep: impl Fn(&egui::epaint::PathShape) -> bool) -> (usize, f32) {
    let options = egui::epaint::TessellationOptions { feathering: false, coarse_tessellation_culling: false, ..Default::default() };
    let mut tessellator = egui::epaint::Tessellator::new(1.0, options, [1, 1], Vec::new());
    let (mut lines, mut farthest) = (0, 0.0_f32);
    for shape in shapes {
        let egui::Shape::Path(path) = &shape else { continue };
        if path.stroke.is_empty() || !keep(path) {
            continue;
        }
        let (bounds, width) = (egui::Rect::from_points(&path.points), path.stroke.width);
        let mut mesh = egui::Mesh::default();
        tessellator.tessellate_shape(shape.clone(), &mut mesh);
        let reach = mesh.vertices.iter().map(|vertex| (bounds.min - vertex.pos).max(vertex.pos - bounds.max).max(ScreenVec::ZERO).length());
        lines += 1;
        farthest = farthest.max(reach.fold(0.0, f32::max) / width);
    }
    (lines, farthest)
}

// A closed path whose corner at (300, 151) turns back nearly on itself: its outline stays near the path instead of
// running a miter spike off the corner.
#[trial]
fn the_outline_of_a_corner_that_turns_back_on_itself_stays_near_the_path() {
    let corners = vec![Knot::corner(p(100.0, 150.0)), Knot::corner(p(300.0, 151.0)), Knot::corner(p(100.0, 152.0))];
    let red = craft_theme::Srgba::rgb(1.0, 0.0, 0.0);
    let mut paths = vec![EditPath::new(1, vec![EditSubpath::new(corners, true)]).colored(Some(red))];
    let selection = PathSelection::default();
    let mut fixture = Fixture::new(move |ui| {
        let view = CanvasView::new(ui.available_rect_before_wrap(), p(200.0, 150.0), 1.0);
        let _ = Canvas::new("Document")
            .view(view)
            .show(ui, |ui, body| BezierOverlay::new("Paths", Bind::bound(&mut paths), &selection).show_at(ui, body.rect));
    });
    fixture.settle();
    let red_line = |path: &egui::epaint::PathShape| path.stroke.color == egui::epaint::ColorMode::Solid(egui::Color32::RED);
    let (lines, farthest) = line_reach(fixture.frame_shapes(), red_line);
    assert!(lines > 0, "the overlay strokes the path");
    assert!(farthest <= 2.0 + 1e-3, "the outline reaches {farthest} line widths past the path");
}

/// The direction handles' lines lie under the marks: in the overlay's kept mesh every handle line's triangles come before
/// the triangles of the handle ends and the anchor marks, so no line crosses a selected anchor's square (a mask's vertex
/// read with the accent line through it) or a handle's end dot.
#[trial]
fn handle_lines_lie_under_the_anchor_marks() {
    let mut h = harness(vec![path_a()]);
    h.update(|st| (st.handles, st.selection) = (HandlesShown::All, sel(1, &[(0, 2)])));
    let anchor = h.screen(p(260.0, 60.0));
    let ends = [h.screen(p(230.0, 20.0)), h.screen(p(290.0, 100.0))];
    let shapes = h.fixture.frame_shapes();
    let near = |q: Pos2, center: Pos2, reach: f32| (q.x - center.x).abs() <= reach && (q.y - center.y).abs() <= reach;
    let mesh = shapes
        .iter()
        .find_map(|shape| match shape {
            egui::Shape::Mesh(mesh) if mesh.vertices.iter().any(|v| near(v.pos, anchor, 1.0)) => Some(mesh),
            _ => None,
        })
        .expect("the anchors and handles paint as one mesh");
    // Each triangle's corners, in paint order.
    let triangles: Vec<[Pos2; 3]> = mesh
        .indices
        .as_chunks::<3>()
        .0
        .iter()
        .filter_map(|tri| {
            let corner = |i: u32| mesh.vertices.get(usize::try_from(i).ok()?).map(|v| v.pos);
            Some([corner(tri[0])?, corner(tri[1])?, corner(tri[2])?])
        })
        .collect();
    // A handle line is a feathered strip from the anchor to the handle's end: each of its triangles has every corner
    // within the line's half width and feather of one of the two points. A mark's corners lie farther out, on its
    // square or circle.
    let at_line_end = |q: Pos2| std::iter::once(anchor).chain(ends).any(|point| q.distance(point) <= 1.6);
    let line = |tri: &[Pos2; 3]| tri.iter().all(|&q| at_line_end(q));
    let lines: Vec<usize> = triangles.iter().enumerate().filter(|(_, tri)| line(tri)).map(|(n, _)| n).collect();
    let long = |n: &usize| egui::Rect::from_points(&triangles[*n]).size().max_elem() > 24.0;
    assert!(lines.iter().filter(|n| long(n)).count() >= 2, "the anchor's handle lines are painted");
    let last_line = *lines.last().expect("the anchor's handle lines are painted");
    for (what, center) in [("the anchor's mark", anchor), ("a handle end", ends[0]), ("the other handle end", ends[1])] {
        let marks: Vec<usize> =
            triangles.iter().enumerate().filter(|(_, tri)| !line(tri) && tri.iter().all(|&q| near(q, center, 12.0))).map(|(n, _)| n).collect();
        let first_mark = *marks.first().unwrap_or_else(|| panic!("{what} is painted"));
        assert!(first_mark > last_line, "{what} (from triangle {first_mark}) is painted over every handle line (the last at {last_line})");
    }
}

/// An open wave of four smooth anchors. The third one's in handle is short, so its end lies within a press's reach of
/// the anchor, as most handles do on a zoomed-out canvas.
fn wave() -> EditPath {
    let knots = vec![
        Knot::smooth(p(60.0, 150.0), p(100.0, 100.0)),
        Knot::smooth(p(200.0, 150.0), p(240.0, 200.0)),
        Knot::new(p(340.0, 150.0), p(335.0, 146.0), p(380.0, 182.0), true),
        Knot::smooth(p(480.0, 150.0), p(520.0, 200.0)),
    ];
    EditPath::new(1, vec![EditSubpath::new(knots, false)])
}

// Direct Selection's anchors and handle ends compete by distance: a press on an anchor takes it even where a shown
// handle end reaches it, the anchor's own or another's, and a press on the handle end still takes the handle. With
// the second anchor selected and its out handle just dragged, a click on the third anchor selects it, and the third
// anchor's out handle, shown now, drags. Before, the handle end within reach took the press, so the neighbour stayed
// unselected and a press where its out handle would be bent the segment instead.
#[trial]
fn a_press_on_an_anchor_takes_it_over_a_shown_handle_end_within_reach() {
    let click = |h: &mut Harness, at: Pos2| {
        h.press_at(at);
        h.release_at(at);
    };
    let (second, third) = (p(200.0, 150.0), p(340.0, 150.0));
    let short_in = p(335.0, 146.0);
    // Where the second anchor's out handle is dragged: a little way, or to just beside the third anchor.
    for to in [p(250.0, 210.0), p(336.0, 153.0)] {
        let mut h = harness(vec![wave()]);
        let at = h.screen(second);
        click(&mut h, at);
        let out = h.screen(p(240.0, 200.0));
        let target = h.screen(to);
        h.drag(out, target - out);
        assert!(matches!(h.last_change(), Some(PathEdit::MoveHandle { knot, side: HandleSide::Out, .. }) if knot == kr(1)), "{:?}", h.last_change());
        assert_eq!(h.state.borrow().selection, sel(1, &[(0, 1)]));
        {
            let st = h.state.borrow();
            let view = st.view.expect("shown");
            let test = |at: Point| BezierOverlay::hit_test(&st.paths, &st.selection, HandlesShown::Selected, &view, view.to_screen(at), 8.0);
            assert!(matches!(test(third), Some(BezierHit::Anchor { knot, .. }) if knot == kr(2)), "{to:?}: {:?}", test(third));
            assert!(
                matches!(test(short_in), Some(BezierHit::Handle { knot, side: HandleSide::In, .. }) if knot == kr(2)),
                "{to:?}: {:?}",
                test(short_in)
            );
        }
        let at = h.screen(third);
        click(&mut h, at);
        assert_eq!(h.state.borrow().selection, sel(1, &[(0, 2)]), "{to:?}: the click on the third anchor selects it");
        let far_out = h.screen(p(380.0, 182.0));
        h.drag(far_out, vec2(0.0, FAR));
        assert!(
            matches!(h.last_change(), Some(PathEdit::MoveHandle { knot, side: HandleSide::Out, .. }) if knot == kr(2)),
            "{to:?}: the third anchor's out handle drags: {:?}",
            h.last_change()
        );
    }

    // The short handle's end itself still takes the press.
    let mut h = harness(vec![wave()]);
    h.update(|st| st.selection = sel(1, &[(0, 1)]));
    let at = h.screen(short_in);
    h.drag(at, vec2(-FAR, 0.0));
    assert!(matches!(h.last_change(), Some(PathEdit::MoveHandle { knot, side: HandleSide::In, .. }) if knot == kr(2)), "{:?}", h.last_change());
    assert_eq!(h.state.borrow().selection, sel(1, &[(0, 1)]), "a handle drag keeps the selection");
}

/// A slow drag smaller than slop moves a handle's end by the drag, also from beside its middle, where a click does
/// nothing, a slow one included; a slow click on an anchor picks it and moves nothing.
#[trial]
fn a_slow_press_drags_a_handle_and_picks_an_anchor() {
    let slowly = |off: ScreenVec, by: ScreenVec| {
        let mut h = harness(vec![path_a()]);
        h.update(|state| state.selection = sel(1, &[(0, 2)]));
        let handle = h.screen(p(290.0, 100.0));
        h.fixture.drag_slowly_at(handle + off, by).settle();
        match h.last_change() {
            None => None,
            Some(PathEdit::MoveHandle { side: HandleSide::Out, to, .. }) => Some(to),
            other => panic!("a move of the handle: {other:?}"),
        }
    };
    let (off, drift) = (vec2(3.0, 0.0), vec2(0.0, 1.0));
    assert_eq!(slowly(off, ScreenVec::ZERO), None, "a slow click moves nothing");
    let (centred, beside) = (slowly(ScreenVec::ZERO, drift).expect("a move"), slowly(off, drift).expect("a move"));
    assert!((centred - beside).hypot() < 0.01, "the handle moves by the drift alone: {beside:?}, {centred:?} from its middle");

    let by = vec2(2.0, 2.0);
    let mut h = harness(vec![path_a()]);
    h.update(|state| state.selection = sel(1, &[(0, 2)]));
    let handle = h.screen(p(290.0, 100.0));
    h.fixture.drag_at(handle, by).settle();
    assert_eq!(h.last_change(), None, "a click moves nothing");
    h.fixture.advance(1.0).drag_slowly_at(handle, by).settle();
    assert!(matches!(h.last_change(), Some(PathEdit::MoveHandle { side: HandleSide::Out, .. })), "{:?}", h.last_change());

    let mut h = harness(vec![path_a()]);
    let anchor = h.screen(p(160.0, 60.0));
    h.fixture.drag_slowly_at(anchor, by).settle();
    assert_eq!(h.last_change(), None, "a slow click moves nothing");
    assert_eq!(h.state.borrow().selection, sel(1, &[(0, 1)]), "it picks the anchor");
}

/// [`two_paths`] under a Convert Point that moves hidden anchors, with the second path's anchors hidden.
fn hidden_convert() -> Harness {
    let mut h = two_paths();
    h.update(|st| {
        st.tool = BezierTool::Convert;
        st.hidden_anchor_move = true;
        st.selection = sel(2, &[]).shown(Some(Vec::new()));
    });
    h
}

// photocraft#12743: the first drag from a hidden anchor moves it in one step and draws the anchors, so the next drag
// converts. The press chooses: Shift pressed during the drag constrains the move and does not pull handles out.
#[trial]
fn convert_moves_a_hidden_anchor_and_converts_it_once_it_is_drawn() {
    let mut h = hidden_convert();
    let at = h.screen(p(140.0, 200.0));
    h.press_at(at);
    h.move_to(at + vec2(60.0, 25.0));
    h.fixture.hold(egui::Modifiers::SHIFT);
    h.move_to(at + vec2(60.0, 5.0));
    assert_eq!(h.state.borrow().paths[1].subpaths[0].knots[1], Knot::corner(p(200.0, 200.0)));
    h.fixture.hold(egui::Modifiers::NONE);
    h.move_to(at + vec2(60.0, 25.0));
    h.release_at(at + vec2(60.0, 25.0));
    {
        let st = h.state.borrow();
        assert_eq!(st.paths[1].subpaths[0].knots[1], Knot::corner(p(200.0, 225.0)));
        assert_eq!(st.selection, sel(2, &[(0, 1)]), "every anchor of the path is drawn");
        assert_eq!(st.seen.iter().filter(|s| **s == Seen::Commit).count(), 1);
    }
    let at = h.screen(p(200.0, 225.0));
    h.drag(at, vec2(40.0, -30.0));
    assert!(matches!(h.last_change(), Some(PathEdit::Convert { out: Some(_), .. })));
}

// A click on empty canvas hides the anchors without an edit; a click on a hidden anchor still converts it.
#[trial]
fn convert_hides_the_anchors_on_an_empty_click_and_a_click_on_a_hidden_one_converts() {
    let mut h = hidden_convert();
    h.update(|st| st.selection = sel(2, &[(0, 1)]));
    let empty = h.screen(p(350.0, 280.0));
    h.press_at(empty);
    h.release_at(empty);
    assert_eq!(h.state.borrow().selection, sel(2, &[]).shown(Some(Vec::new())));
    assert!(h.state.borrow().changes.is_empty());
    let at = h.screen(p(140.0, 200.0));
    h.press_at(at);
    h.release_at(at);
    assert!(matches!(h.last_change(), Some(PathEdit::Convert { out: None, .. })));
}

// Without the host's opt-in, with a modifier at the press and from the end of an open subpath the drag converts.
#[trial]
fn other_drags_from_a_hidden_anchor_still_convert() {
    for (enabled, path, at, mods) in [
        (false, 2, p(140.0, 200.0), egui::Modifiers::NONE),
        (true, 1, p(60.0, 60.0), egui::Modifiers::NONE),
        (true, 2, p(140.0, 200.0), egui::Modifiers::ALT),
        (true, 2, p(140.0, 200.0), egui::Modifiers::SHIFT),
    ] {
        let mut h = hidden_convert();
        h.update(|st| {
            st.hidden_anchor_move = enabled;
            st.selection = sel(path, &[]).shown(Some(Vec::new()));
        });
        h.fixture.hold(mods);
        let at = h.screen(at);
        h.drag(at, vec2(60.0, 25.0));
        assert!(matches!(h.last_change(), Some(PathEdit::Convert { out: Some(_), .. })), "{enabled} {path} {mods:?}");
    }
}
