//! `TransformBox`, `TransformOverlay` and `TransformTool`: the parts the pointer takes, what each drag does, the
//! keys, the readout and the overlay's edits.

use super::presses::Presses;
use craft_behavior::geometry::quad::{BoxAllow, BoxHandles, BoxPart, BoxRules, BoxState, ScaleRule, TransformMode};
use craft_behavior::geometry::{SnapKind, SnapLine, SnapOptions, SnapSuspend, SnapTarget, SnapTargets};
use craft_behavior::kurbo::{Affine, Point, Rect};
use craft_behavior::{CanvasView, Cursor, CursorBadge, CursorIcon, EditEvent, GesturePhase, PaintedCursor, RulerUnits, Ticks};
use craft_draw::ui::transform::{
    BoundsReach, BoxLook, BoxReadout, BoxSnapLines, HandlePlacement, LineEnd, LineEndDrag, LineEnds, LineLook, LineSide, LineSideDrag, RotateZone,
    TransformBox, TransformBoxOutput, TransformEdit, TransformOverlay, TransformReach, TransformSession, TransformSettings,
};
use craft_keymap::{Mods, Platform};
use craft_ui::canvas::{Canvas, RulerText, Snap};
use craft_ui::canvas::{Guide, GuideKey};
use craft_ui::canvas_controls::Guides;
use craft_ui::contract::{Bind, Props as _, Show as _, ShowContainer as _};
use craft_ui::dialog::Dialog;
use craft_ui::runtime::env::UnitKind;
use craft_ui::runtime::overlay::CloseReason;
use craft_ui::sections::{DialogRole, FooterButton};
use craft_ui::testing::input::key_press;
use craft_ui::testing::{Fixture, ToolFixture, pointer, trial};
use egui::{Key, Modifiers, Pos2, Shape, Vec2};
use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::sync::Arc;

/// The box before any drag, in document units.
const RECT: Rect = Rect::new(100.0, 80.0, 300.0, 220.0);

#[derive(Clone, Copy, Debug, PartialEq)]
enum Seen {
    Begin,
    Update,
    Commit,
    Cancel,
    Set,
}

#[derive(Clone)]
struct Config {
    rules: BoxRules,
    zone: RotateZone,
    /// Where the rotate pointer shows over the outside.
    pointer_reach: Option<BoundsReach>,
    inside_moves: bool,
    reference_point: bool,
    pixel_grid: bool,
    mods: Option<Mods>,
    rotation: f64,
    flip: bool,
    guides: bool,
    snap: bool,
    /// The box is `TransformBox::text_frame`; `rules`, `zone`, `inside_moves` and `reference_point` are then unused.
    text_frame: bool,
    /// Show the frame only while hovered or while its part owns the pointer.
    hover_frame: bool,
    overflow: bool,
    /// The canvas's rulers on both axes.
    rulers: Option<RulerText>,
    /// The host keeps the box in f32, as a text layer keeps its box, and gives it back with its centre as the pivot.
    f32_host: bool,
    centre_mark: bool,
    look: BoxLook,
    /// The host's handle side, `None` for the theme's.
    handle_side: Option<f32>,
    line: Option<LineLook>,
    /// Snap targets beside the guides at [`SNAP_XS`].
    targets: Vec<SnapTarget>,
    past_spans: bool,
    /// The key that suspends the canvas's snapping.
    suspend: SnapSuspend,
    /// egui runs each frame twice and gives the frame's input to its first pass only.
    twice: bool,
    /// Free Transform's reference point pointer (`TransformOverlay::reference_point_pointer`).
    reference_pointer: bool,
    /// Free Transform's arrow inside the box (`TransformOverlay::inside_arrow_pointer`).
    inside_arrow: bool,
    /// What of the box takes the pointer and the keys.
    reach: TransformReach,
    /// Whether Enter and Escape from the canvas session are the box's.
    session_commit: bool,
    placement: HandlePlacement,
    snapshot: u64,
    enabled: bool,
    read_only: bool,
}

/// What the host keeps of the box and what the passes reported.
struct Host {
    state: BoxState,
    shown: Option<BoxState>,
    before: Option<BoxState>,
    events: Vec<Seen>,
    applied: usize,
    discarded: usize,
    picked: Option<BoxPart>,
    hovered: Option<BoxPart>,
    clicks: Vec<(BoxPart, Point)>,
    id: egui::Id,
    view: CanvasView,
    guide_events: usize,
    /// The snap lines the last pass reported.
    snapped: usize,
    /// Those lines.
    snap_lines: Vec<SnapLine>,
    /// Every free line end drag the passes reported.
    line_ends: Vec<LineEndDrag>,
    /// Every drag of a line's side handle the passes reported.
    line_sides: Vec<LineSideDrag>,
    turns: Vec<Option<f64>>,
    /// The host's value and the box the passes reported from a press.
    snapshots: Vec<(u64, Option<BoxState>)>,
}

struct Harness {
    fixture: Fixture,
    host: Rc<RefCell<Host>>,
    /// What the next pass shows; a trial changes it between frames (a modifier pressed mid-drag).
    config: Rc<RefCell<Config>>,
}

fn defaults() -> Config {
    Config {
        rules: BoxRules::default(),
        zone: RotateZone::Outside,
        pointer_reach: None,
        inside_moves: true,
        reference_point: true,
        pixel_grid: false,
        mods: None,
        rotation: 0.0,
        flip: false,
        guides: false,
        snap: false,
        text_frame: false,
        hover_frame: false,
        overflow: false,
        rulers: None,
        f32_host: false,
        centre_mark: false,
        look: BoxLook::Standard,
        handle_side: None,
        line: None,
        targets: Vec::new(),
        past_spans: false,
        suspend: SnapSuspend::Control,
        twice: false,
        reference_pointer: false,
        inside_arrow: false,
        reach: TransformReach::Box,
        session_commit: true,
        placement: HandlePlacement::Document,
        snapshot: 1,
        enabled: true,
        read_only: false,
    }
}

/// `state` as a host that keeps it in f32 gives it back: each corner rounded to f32, the pivot at the centre.
fn kept_in_f32(state: &BoxState) -> BoxState {
    let quad = state.quad.map(|p| Point::new(f64::from(p.x as f32), f64::from(p.y as f32)));
    BoxState::new(quad, quad[0].midpoint(quad[2]))
}

fn harness(state: BoxState, setup: impl FnOnce(&mut Config)) -> Harness {
    let mut config = defaults();
    setup(&mut config);
    let shown_config = Rc::new(RefCell::new(config));
    let kept_config = Rc::clone(&shown_config);
    let host = Rc::new(RefCell::new(Host {
        state,
        shown: None,
        before: None,
        events: Vec::new(),
        applied: 0,
        discarded: 0,
        picked: None,
        hovered: None,
        clicks: Vec::new(),
        id: egui::Id::NULL,
        view: CanvasView::new(egui::Rect::NOTHING, Point::ZERO, 1.0),
        guide_events: 0,
        snapped: 0,
        snap_lines: Vec::new(),
        line_ends: Vec::new(),
        line_sides: Vec::new(),
        turns: Vec::new(),
        snapshots: Vec::new(),
    }));
    let shown_host = Rc::clone(&host);
    let mut guides = vec![Guide::new(GuideKey::new(1), craft_behavior::Axis::Y, 300.0)];
    let mut targets = SnapTargets::new();
    for x in SNAP_XS {
        targets.add(SnapTarget::new(craft_behavior::Axis::Y, x, SnapKind::Guide));
    }
    for target in &shown_config.borrow().targets {
        targets.add(*target);
    }
    if shown_config.borrow().past_spans {
        targets = targets.reach_past_spans();
    }
    let targets = Arc::new(targets);
    let mut fixture = Fixture::new(move |ui| {
        let room = ui.available_rect_before_wrap();
        let config = shown_config.borrow().clone();
        // A box on the pixel grid alone has the grid through a snap that snaps to nothing.
        let mut options = SnapOptions::default();
        options.on = config.snap;
        options.suspend = config.suspend;
        let snap = Snap::new(Arc::clone(&targets), options).whole_pixels(config.pixel_grid);
        let view = CanvasView::new(room, Point::new(f64::from(room.width()) / 2.0, f64::from(room.height()) / 2.0), 1.0)
            .rotation(config.rotation)
            .flip_x(config.flip);
        let state = {
            let mut host = shown_host.borrow_mut();
            host.view = view;
            host.state
        };
        let canvas_id = ui.scope_id().with("document canvas");
        let mut canvas = Canvas::new("Document").id(canvas_id).view(view);
        if config.snap || config.pixel_grid {
            canvas = canvas.snap(snap);
        }
        if let Some(ruler) = config.rulers {
            canvas = canvas.rulers(ruler, ruler);
        }
        let canvas = canvas.show(ui, |ui, body| {
            let mut guide_edits = 0;
            if config.guides {
                let output = Guides::new("Guides", canvas_id, Bind::bound(&mut guides)).interactive(true).show_at(ui, body.rect);
                guide_edits = usize::from(!output.edit.events.is_empty());
            }
            let frame_id = egui::Id::unique("hover frame");
            let frame_rect = egui::Rect::from_two_pos(view.to_screen(RECT.origin()), view.to_screen(Point::new(RECT.x1, RECT.y1))).expand(8.0);
            let hovered = ui.ctx().pointer_hover_pos().is_some_and(|pos| frame_rect.contains(pos));
            if config.hover_frame && !hovered && craft_ui::runtime::pointer::active_part(ui.ctx(), frame_id).is_none() {
                return None;
            }
            let mut control = if config.text_frame {
                TransformBox::text_frame("Free Transform", Bind::given(state), RECT).overflow(config.overflow)
            } else {
                TransformBox::new("Free Transform", Bind::given(state), RECT, 0.0)
                    .rules(config.rules)
                    .rotate_zone(config.zone)
                    .inside_moves(config.inside_moves)
                    .reference_point(config.reference_point)
                    .centre_mark(config.centre_mark)
                    .reference_point_pointer(config.reference_pointer)
                    .inside_arrow_pointer(config.inside_arrow)
                    .look(config.look)
            };
            if let Some(mods) = config.mods {
                control = control.mods(mods);
            }
            if let Some(line) = config.line {
                control = control.line(line);
            }
            if let Some(reach) = config.pointer_reach {
                control = control.rotate_pointer_reach(reach);
            }
            if let Some(side) = config.handle_side {
                control = control.handle_side(side);
            }
            control = control
                .reach(config.reach)
                .session_commit(config.session_commit)
                .handle_placement(config.placement)
                .press_data(config.snapshot)
                .automation_key("transform")
                .enabled(config.enabled)
                .read_only(config.read_only);
            if config.hover_frame {
                control = control.id(frame_id);
            }
            Some((control.show_at(ui, body.rect), guide_edits))
        });
        if config.twice && ui.ctx().current_pass_index() == 0 {
            ui.ctx().request_discard("the frame runs twice");
        }
        if let Some(Some((output, guide_edits))) = canvas.inner {
            let mut host = shown_host.borrow_mut();
            host.shown = output.edit.shown.as_ref().and_then(|value| value.same()).map(|value| **value);
            host.guide_events += guide_edits;
            absorb(&mut host, &output, config.f32_host);
            host.clicks.extend(output.clicked);
        }
    });
    fixture.settle();
    Harness { fixture, host, config: kept_config }
}

/// Takes what a pass reported into the host: the snap lines, a free line end's drag, the apply and discard counts, the
/// part the keys act on and the part under the pointer, and each edit event into the box the host keeps.
fn absorb(host: &mut Host, output: &TransformBoxOutput, f32_host: bool) {
    if let Some(snapshot) = output.press_data::<u64>() {
        host.snapshots.push((snapshot, output.press_state));
    }
    host.turns.push(output.turn);
    host.snapped = output.snapped.len();
    host.snap_lines.clone_from(&output.snapped);
    if let Some(drag) = output.line_end {
        host.line_ends.push(drag);
    }
    if let Some(drag) = output.line_side {
        host.line_sides.push(drag);
    }
    host.id = output.edit.response.id;
    host.applied += usize::from(output.apply.is_some());
    host.discarded += usize::from(output.discard);
    (host.picked, host.hovered) = (output.picked, output.hovered);
    for event in &output.edit.events {
        match event {
            EditEvent::Begin { .. } => {
                host.events.push(Seen::Begin);
                host.before = Some(host.state);
            }
            EditEvent::Update { value, .. } => {
                host.events.push(Seen::Update);
                host.state = if f32_host { kept_in_f32(value) } else { *value };
            }
            EditEvent::Commit { after, .. } => {
                host.events.push(Seen::Commit);
                host.state = if f32_host { kept_in_f32(after) } else { *after };
            }
            EditEvent::Set { after, .. } => {
                host.events.push(Seen::Set);
                host.state = *after;
            }
            EditEvent::Cancel { .. } => {
                host.events.push(Seen::Cancel);
                host.state = host.before.take().unwrap_or(host.state);
            }
            _ => {}
        }
    }
}

fn upright() -> Harness {
    harness(BoxState::from_rect(RECT), |_| {})
}

fn frame(h: &mut Harness, events: Vec<egui::Event>) {
    h.fixture.frame(events);
}

impl Harness {
    fn screen(&self, p: Point) -> Pos2 {
        self.host.borrow().view.to_screen(p)
    }

    fn state(&self) -> BoxState {
        self.host.borrow().state
    }
}

/// The x of the vertical snap targets of a box with `Config::snap`: 10 units right of an inside point away from the
/// reference point and of the right edge.
const SNAP_XS: [f64; 2] = [160.0, 310.0];

/// A screen displacement.
fn by(x: f32, y: f32) -> Vec2 {
    Vec2::new(x, y)
}

/// The host's value and the box at the press come back on every pass of the drag, the release included, though the
/// host gives another value and the box moves meanwhile; after the release nothing is reported.
#[trial]
fn a_drag_hands_back_the_hosts_value_and_the_box_from_its_press() {
    let start = BoxState::from_rect(RECT);
    let mut h = harness(start, |config| config.twice = true);
    let from = h.screen(Point::new(150.0, 120.0));
    frame(&mut h, vec![pointer::moved(from)]);
    frame(&mut h, vec![pointer::press(from)]);
    h.config.borrow_mut().snapshot = 2;
    frame(&mut h, vec![pointer::moved(from + by(20.0, 0.0))]);
    frame(&mut h, vec![pointer::moved(from + by(40.0, 0.0))]);
    frame(&mut h, vec![pointer::release(from + by(40.0, 0.0))]);
    let during = h.host.borrow().snapshots.len();
    assert_ne!(h.host.borrow().state, start, "the drag moved the box");
    frame(&mut h, Vec::new());
    let host = h.host.borrow();
    assert_eq!(host.snapshots.len(), during, "nothing is reported once the press has ended");
    assert!(host.snapshots.len() >= 4, "the press, both moves and the release report it: {:?}", host.snapshots);
    assert!(host.snapshots.iter().all(|(value, state)| *value == 1 && *state == Some(start)), "the press's own value and box: {:?}", host.snapshots);
}

#[trial]
fn a_keyed_box_numbers_its_corners_then_its_edges_and_names_its_anchor_and_box() {
    let h = upright();
    let keys = ["transform.box", "transform.anchor", "transform.handle.0", "transform.handle.2", "transform.handle.4", "transform.handle.7"];
    let nodes: Vec<_> = keys.iter().map(|key| h.fixture.tree().find_key(key)).collect();
    for (key, found) in keys.iter().zip(&nodes) {
        assert_eq!(found.len(), 1, "{key}");
    }
    let centre = |at: usize| h.fixture.tree().bounds_of(nodes[at][0]).expect("bounds").center();
    assert!(centre(2).x < centre(3).x && centre(2).y < centre(3).y, "corner 0 stands above and left of corner 2");
    assert!(centre(4).y < centre(3).y && centre(5).x < centre(3).x, "edge 4 is the top side, edge 7 the left side");
}

#[trial]
fn a_pixel_grid_box_fed_back_as_state_does_not_drift_over_a_drag() {
    let mut h = harness(BoxState::from_rect(RECT), |config| config.pixel_grid = true);
    let from = h.screen(Point::new(300.0, 220.0));
    frame(&mut h, vec![pointer::moved(from)]);
    frame(&mut h, vec![pointer::press(from)]);
    for step in 1..=12 {
        frame(&mut h, vec![pointer::moved(from + by(0.4 * step as f32, 0.3 * step as f32))]);
    }
    let held = h.state();
    frame(&mut h, vec![pointer::release(from + by(4.8, 3.6))]);
    frame(&mut h, Vec::new());
    for corner in h.state().quad {
        assert!((corner.x - corner.x.round()).abs() < 1e-9 && (corner.y - corner.y.round()).abs() < 1e-9, "{corner:?} is on whole units");
    }
    assert!((h.state().quad[2].x - held.quad[2].x).abs() <= 1.0, "no drift from the held box to the committed one");
}

/// Rounding the box moves its sides, so a reference point on one of its nine points goes with them; a point placed by
/// hand keeps its place.
#[trial]
fn a_box_rounded_to_the_pixel_grid_keeps_its_reference_point_on_its_place() {
    use craft_behavior::Anchor9;
    // Not the dragged corner itself: a press there takes the reference point.
    for anchor in Anchor9::ALL.into_iter().filter(|&anchor| anchor != Anchor9::BottomRight) {
        let start = BoxState::from_rect(RECT);
        let start = BoxState::new(start.quad, start.point_at(anchor));
        let mut h = harness(start, |config| config.pixel_grid = true);
        // The scale keeps the proportions, so the box takes fractions of a unit that the grid rounds away.
        let from = h.screen(start.quad[2]);
        frame(&mut h, vec![pointer::moved(from)]);
        frame(&mut h, vec![pointer::press(from)]);
        frame(&mut h, vec![pointer::moved(from + by(20.4, 15.4))]);
        frame(&mut h, vec![pointer::moved(from + by(23.4, 17.4))]);
        frame(&mut h, vec![pointer::release(from + by(23.4, 17.4))]);
        frame(&mut h, Vec::new());
        let state = h.state();
        assert_ne!(state.quad[2], start.quad[2], "{anchor:?}: the drag scaled the box");
        assert_eq!(state.quad[2], Point::new(state.quad[2].x.round(), state.quad[2].y.round()), "{anchor:?}: on whole units");
        assert_eq!(state.anchor_of_pivot(), Some(anchor), "the reference point stays on its place of the box");
    }
}

#[trial]
fn a_release_with_the_pointer_gone_is_not_a_click_outside() {
    let mut h = upright();
    let at = h.screen(Point::new(340.0, 260.0));
    frame(&mut h, vec![pointer::moved(at)]);
    frame(&mut h, vec![pointer::press(at)]);
    frame(&mut h, vec![pointer::gone()]);
    frame(&mut h, vec![pointer::release(at)]);
    frame(&mut h, Vec::new());
    assert_eq!(h.host.borrow().applied, 0);
}

#[trial]
fn the_control_key_turns_snapping_off_unless_it_distorts_the_dragged_corner() {
    // (os, the Control key there, the press point, whether Control changes that drag)
    let cases = [
        (Platform::Mac, Mods::CTRL, Point::new(150.0, 120.0), false),
        (Platform::Windows, Mods::CMD, Point::new(150.0, 120.0), false),
        (Platform::Windows, Mods::CMD, Point::new(300.0, 220.0), true),
    ];
    for (os, control, at, distorts) in cases {
        for held in [None, Some(control)] {
            let mut h = harness(BoxState::from_rect(RECT), |config| {
                config.snap = true;
                config.mods = held;
                // Unlinked, so a plain corner drag follows the pointer exactly and the snapped corner lands on 310.
                config.rules = BoxRules::default().with_aspect_linked(false);
            });
            h.fixture.os(os);
            let from = h.screen(at);
            frame(&mut h, vec![pointer::moved(from)]);
            frame(&mut h, vec![pointer::press(from)]);
            frame(&mut h, vec![pointer::moved(from + by(4.0, 0.0))]);
            frame(&mut h, vec![pointer::moved(from + by(7.0, 0.0))]);
            frame(&mut h, vec![pointer::release(from + by(7.0, 0.0))]);
            let moved = h.state().quad[2].x - RECT.x1;
            let snaps = held.is_none() || distorts;
            let expected = if snaps { 10.0 } else { 7.0 };
            assert!((moved - expected).abs() < 1e-6, "{os:?} {held:?} at {at:?}: moved {moved}, expected {expected}");
        }
    }
}

/// The box's rules with a plain corner or edge drag following the pointer exactly.
fn free_rules() -> BoxRules {
    BoxRules::default().with_scale(ScaleRule::Free).with_aspect_linked(false)
}

/// Moves the pointer to `at` and lets the pass settle, so the hovered part is the one under `at`.
fn hover(h: &mut Harness, at: Point) {
    let to = h.screen(at);
    frame(h, vec![pointer::moved(to)]);
    frame(h, Vec::new());
}

/// Presses at `from`, moves in two steps (the first starts the drag) to `to`, and releases there.
fn drag(h: &mut Harness, from: Point, to: Point) {
    let (start, end) = (h.screen(from), h.screen(to));
    frame(h, vec![pointer::moved(start)]);
    frame(h, vec![pointer::press(start)]);
    frame(h, vec![pointer::moved(start + (end - start) * 0.5)]);
    frame(h, vec![pointer::moved(end)]);
    frame(h, vec![pointer::release(end)]);
    frame(h, Vec::new());
}

/// The dragged edge itself snaps, not the pointer, from a press on either side of it: 3 short of the guide at 310 it
/// lands on it, and short of the guide's reach it stays where the drag put it (storytold/photocraft#28326).
#[trial]
fn an_edge_pressed_beside_its_line_snaps_the_edge() {
    for beside in [5.0, 0.0, -5.0] {
        for (by, want) in [(7.0, 310.0), (-30.0, 270.0)] {
            let mut h = harness(BoxState::from_rect(RECT), |config| config.snap = true);
            let press = Point::new(RECT.x1 + beside, 150.0);
            drag(&mut h, press, Point::new(press.x + by, press.y));
            let right = h.state().quad[1].x;
            assert!((right - want).abs() < 1e-6, "pressed {beside} beside the edge and dragged by {by}, it lies at {right}");
        }
    }
}

#[trial]
fn a_secondary_or_middle_drag_leaves_the_box() {
    for button in [pointer::middle as fn(Pos2, bool) -> egui::Event, pointer::secondary] {
        for point in [Point::new(150.0, 120.0), Point::new(RECT.x1, RECT.y1)] {
            let mut h = upright();
            let before = h.state();
            let at = h.screen(point);
            let end = at + by(35.0, 25.0);
            for events in [vec![pointer::moved(at)], vec![button(at, true)], vec![pointer::moved(end)], vec![button(end, false)]] {
                frame(&mut h, events);
            }
            assert_eq!(h.state(), before);
            assert_eq!(h.host.borrow().applied, 0);
        }
    }
    let mut h = upright();
    let before = h.state();
    drag(&mut h, Point::new(150.0, 120.0), Point::new(180.0, 140.0));
    assert_ne!(h.state(), before);

    let mut tool = ToolFixture::new("Document", Presses::default());
    let at = tool.canvas().rect.center();
    for button in [pointer::middle as fn(Pos2, bool) -> egui::Event, pointer::secondary] {
        let end = at + by(30.0, 20.0);
        for events in [vec![pointer::moved(at)], vec![button(at, true)], vec![pointer::moved(end)], vec![button(end, false)]] {
            tool.fixture().frame(events);
        }
    }
    assert_eq!(tool.tool().count, 0, "neither button starts the tool");
}

#[trial]
fn a_handle_past_the_view_stays_in_reach_at_its_edge() {
    for placement in [HandlePlacement::Document, HandlePlacement::InView] {
        let state = BoxState::from_rect(Rect::new(-80.0, -80.0, 200.0, 220.0));
        let mut h = harness(state, |config| {
            config.placement = placement;
            config.rules = free_rules();
            config.inside_moves = false;
        });
        let view = h.host.borrow().view;
        let corner = view.to_screen(state.quad[0]);
        assert!(corner.x < view.rect.left());
        let at = view.rect.min;
        let end = at + by(35.0, 25.0);
        for events in [vec![pointer::moved(at)], vec![pointer::press(at)], vec![pointer::moved(end)], vec![pointer::release(end)]] {
            frame(&mut h, events);
        }
        if placement == HandlePlacement::InView {
            assert_ne!(h.state(), state, "the visible handle takes the drag");
            assert_eq!(h.state().quad[2], state.quad[2], "the opposite corner stays in place");
        } else {
            assert_eq!(h.state(), state, "the document handle stays outside the view");
        }
    }
}

#[trial]
fn a_rotate_drag_past_half_a_turn_reports_the_unwrapped_turn() {
    let mut h = harness(BoxState::from_rect(RECT), |config| {
        config.zone = RotateZone::Handle;
        config.twice = true;
    });
    let reach: Vec<_> = (1..80)
        .map(|up| Point::new(RECT.center().x, RECT.y0 - f64::from(up)))
        .filter(|&point| {
            hover(&mut h, point);
            h.host.borrow().hovered == Some(BoxPart::Outside)
        })
        .collect();
    assert!(!reach.is_empty());
    let centre = h.screen(RECT.center());
    let at = h.screen(reach[reach.len() / 2]);
    frame(&mut h, vec![pointer::moved(at)]);
    frame(&mut h, vec![pointer::press(at)]);
    let radius = (at - centre).length();
    for step in 1..=12 {
        let angle = -std::f32::consts::FRAC_PI_2 + step as f32 * std::f32::consts::PI / 12.0 * 1.5;
        frame(&mut h, vec![pointer::moved(centre + Vec2::angled(angle) * radius)]);
    }
    assert!(h.host.borrow().turns.iter().flatten().next().is_some(), "the begin reports a turn");
    let end = centre + Vec2::angled(std::f32::consts::PI) * radius;
    let before_release = h.host.borrow().turns.len();
    frame(&mut h, vec![pointer::release(end)]);
    assert!(h.host.borrow().turns[before_release..].iter().flatten().any(|turn| turn.abs() > 180.0), "the commit reports the turn");
    assert!(h.host.borrow().turns.iter().flatten().any(|turn| turn.abs() > 180.0));
    assert!(h.state().angle().abs() <= 180.0);
    let mut h = harness(BoxState::from_rect(RECT), |config| config.zone = RotateZone::Handle);
    let at = h.screen(reach[reach.len() / 2]);
    frame(&mut h, vec![pointer::moved(at)]);
    frame(&mut h, vec![pointer::press(at)]);
    frame(&mut h, vec![pointer::moved(at + by(30.0, 0.0))]);
    frame(&mut h, vec![key_press(Key::Escape, Modifiers::NONE)]);
    assert_eq!(h.host.borrow().turns.last(), Some(&None));
}

/// A handle's accessible location follows the box in the same frame as its painted preview.
#[trial]
fn a_dragged_corner_reports_its_current_location() {
    let mut h = harness(BoxState::from_rect(RECT), |config| config.rules = free_rules());
    let start = h.screen(Point::new(RECT.x1, RECT.y0));
    let end = start + Vec2::new(-40.0, 20.0);
    frame(&mut h, vec![pointer::moved(start)]);
    frame(&mut h, vec![pointer::press(start)]);
    frame(&mut h, vec![pointer::moved(end)]);
    let first_move_passes = h.fixture.passes();
    frame(&mut h, vec![pointer::moved(end + Vec2::new(-10.0, 5.0))]);
    assert!(h.fixture.passes() <= first_move_passes, "a continued drag needs no extra pass");
    let shown = h.host.borrow().shown.unwrap();
    let painted_corner = h.screen(shown.quad[1]);
    let accessible_corner = h.fixture.by_label("Top right corner").unwrap().rect.center();
    assert!((accessible_corner - painted_corner).length() < 0.5, "accessible {accessible_corner:?}, painted {painted_corner:?}");
}

#[trial]
fn an_edge_takes_a_press_along_its_side_and_a_corner_wins_where_both_reach() {
    let mut h = harness(BoxState::from_rect(RECT), |config| config.rules = free_rules());
    // The right edge runs from (300, 80) to (300, 220); its middle is (300, 150).
    hover(&mut h, Point::new(300.0, 110.0));
    assert_eq!(h.host.borrow().hovered, Some(BoxPart::Edge(1)), "a press along the side, away from its middle and from the corners");
    hover(&mut h, Point::new(300.0, 84.0));
    assert_eq!(h.host.borrow().hovered, Some(BoxPart::Corner(1)), "where a corner and the side both reach, the corner");
    hover(&mut h, Point::new(300.0, 150.0));
    assert_eq!(h.host.borrow().hovered, Some(BoxPart::Edge(1)), "the middle still takes the edge");
    drag(&mut h, Point::new(300.0, 110.0), Point::new(320.0, 110.0));
    let quad = h.state().quad;
    assert!((quad[1].x - 320.0).abs() < 1e-6 && (quad[2].x - 320.0).abs() < 1e-6, "the dragged side moved: {quad:?}");
    assert!((quad[0].x - RECT.x0).abs() < 1e-6 && (quad[3].x - RECT.x0).abs() < 1e-6, "the far side stayed: {quad:?}");
}

#[trial]
fn an_edge_band_grabs_a_side_from_inside_the_box_along_its_whole_length() {
    // A frame like a paragraph's: nothing inside moves it, so a press inside is the side's or nothing's.
    let paragraph = |band: f32| {
        harness(BoxState::from_rect(RECT), |config| {
            config.rules = free_rules().with_edge_band(band);
            config.inside_moves = false;
            config.reference_point = false;
        })
    };
    // The right edge runs from (300, 80) to (300, 220); 6 points inside it, away from its middle handle.
    let inside = Point::new(294.0, 110.0);
    let mut plain = paragraph(0.0);
    hover(&mut plain, inside);
    assert_ne!(plain.host.borrow().hovered, Some(BoxPart::Edge(1)), "without a band the side reaches outside only");

    let mut h = paragraph(8.0);
    hover(&mut h, inside);
    assert_eq!(h.host.borrow().hovered, Some(BoxPart::Edge(1)), "within the band inside the box, the side");
    hover(&mut h, Point::new(200.0, 110.0));
    assert_eq!(h.host.borrow().hovered, None, "the middle of the box is past the band");
    drag(&mut h, inside, Point::new(314.0, 110.0));
    let quad = h.state().quad;
    // As from its handle, the side moves by the drag (20 units) and keeps its distance to the pointer.
    assert!((quad[1].x - 320.0).abs() < 1e-6 && (quad[2].x - 320.0).abs() < 1e-6, "the grab dragged the side as its handle: {quad:?}");
    assert!((quad[0].x - RECT.x0).abs() < 1e-6, "the far side stayed: {quad:?}");
}

#[trial]
fn the_arrows_move_the_whole_box_after_a_handle_drag_leaves_focus_on_the_handle() {
    let mut h = harness(BoxState::from_rect(RECT), |config| config.rules = free_rules());
    drag(&mut h, Point::new(300.0, 220.0), Point::new(320.0, 240.0));
    let before = h.state().quad;
    h.fixture.key(egui::Key::ArrowRight, egui::Modifiers::NONE).settle();
    let after = h.state().quad;
    for (a, b) in before.iter().zip(&after) {
        assert!((b.x - a.x - 1.0).abs() < 1e-6 && (b.y - a.y).abs() < 1e-6, "every corner moved one unit right: {before:?} -> {after:?}");
    }
}

#[trial]
fn a_hidden_reference_point_still_follows_alt_and_the_centre_moves_a_small_box() {
    // An Alt press inside moves the hidden point to the press, and a drag moves it on.
    let mut h = harness(BoxState::from_rect(RECT), |config| {
        config.reference_point = false;
        config.mods = Some(Mods::ALT);
    });
    drag(&mut h, Point::new(150.0, 120.0), Point::new(170.0, 130.0));
    let pivot = h.state().pivot;
    assert!((pivot.x - 170.0).abs() < 0.5 && (pivot.y - 130.0).abs() < 0.5, "the pivot follows the Alt drag: {pivot:?}");
    assert_eq!(h.state().quad, BoxState::from_rect(RECT).quad, "the box itself did not move");

    // A box smaller than two handle reaches: its middle is the whole box's.
    let small = Rect::new(100.0, 80.0, 110.0, 90.0);
    let mut h = harness(BoxState::from_rect(small), |config| config.reference_point = false);
    drag(&mut h, Point::new(105.0, 85.0), Point::new(135.0, 105.0));
    let corner = h.state().quad[0];
    assert!((corner.x - 130.0).abs() < 1.0 && (corner.y - 100.0).abs() < 1.0, "the small box moved by the drag: {corner:?}");
}

#[trial]
fn a_text_frame_edge_drag_stops_at_its_minimum_side_and_alt_mirrors_about_the_centre_also_mid_drag() {
    let edge = Point::new(300.0, 110.0);
    let past = Point::new(50.0, 110.0);
    let text = |mods: Option<Mods>| {
        harness(BoxState::from_rect(RECT), |config| {
            config.text_frame = true;
            config.mods = mods;
        })
    };

    let mut h = text(None);
    drag(&mut h, edge, past);
    let quad = h.state().quad;
    assert!((quad[1].x - quad[0].x - 4.0).abs() < 1e-6, "the dragged side stops 4 units from the opposite one: {quad:?}");

    let mut h = text(Some(Mods::ALT));
    drag(&mut h, edge, past);
    let quad = h.state().quad;
    assert!((quad[0].x - 198.0).abs() < 1e-6 && (quad[1].x - 202.0).abs() < 1e-6, "both sides stop 2 units from the centre: {quad:?}");

    // Alt pressed during the drag: the next move mirrors.
    let mut h = text(None);
    let (start, mid, end) = (h.screen(edge), h.screen(Point::new(290.0, 110.0)), h.screen(past));
    frame(&mut h, vec![pointer::moved(start)]);
    frame(&mut h, vec![pointer::press(start)]);
    frame(&mut h, vec![pointer::moved(mid)]);
    frame(&mut h, vec![pointer::moved(mid + by(-4.0, 0.0))]);
    h.config.borrow_mut().mods = Some(Mods::ALT);
    frame(&mut h, vec![pointer::moved(end)]);
    frame(&mut h, vec![pointer::release(end)]);
    let quad = h.state().quad;
    assert!((quad[0].x - 198.0).abs() < 1e-6 && (quad[1].x - 202.0).abs() < 1e-6, "Alt pressed mid-drag mirrors on the next move: {quad:?}");
}

// A host that applies every move and keeps the box in f32 (a text layer) gives each proposal back rounded: that is the
// proposal, not a change of the document under the drag, so every move of the drag reaches the host and the commit
// holds the last one.
#[trial]
fn a_text_frame_fed_back_through_an_f32_host_follows_every_move_to_the_commit() {
    let mut h = harness(BoxState::from_rect(RECT), |config| {
        config.text_frame = true;
        config.f32_host = true;
        config.rotation = 0.37;
    });
    let (start, mid, end) = (h.screen(Point::new(200.0, 220.0)), h.screen(Point::new(200.0, 250.0)), h.screen(Point::new(200.0, 280.0)));
    frame(&mut h, vec![pointer::moved(start)]);
    frame(&mut h, vec![pointer::press(start)]);
    frame(&mut h, vec![pointer::moved(mid)]);
    let first = h.state().quad[2].y;
    frame(&mut h, vec![pointer::moved(end)]);
    let second = h.state().quad[2].y;
    frame(&mut h, vec![pointer::release(end)]);
    frame(&mut h, Vec::new());
    let events = h.host.borrow().events.clone();
    assert!(!events.contains(&Seen::Cancel), "the rounded write-back cancels nothing: {events:?}");
    assert!((first - 250.0).abs() < 0.01 && (second - 280.0).abs() < 0.01, "each move reaches the host: {first} {second}");
    assert!((h.state().quad[2].y - 280.0).abs() < 0.01 && events.last() == Some(&Seen::Commit), "the commit holds the last move");
}

/// A hover-revealed frame remains declared through release after its drag leaves the original box.
#[trial]
fn a_hover_frame_commits_a_drag_released_outside() {
    let mut h = harness(BoxState::from_rect(RECT), |config| {
        config.text_frame = true;
        config.hover_frame = true;
    });
    let start = h.screen(Point::new(300.0, 150.0));
    let end = start + by(120.0, 0.0);
    frame(&mut h, vec![pointer::moved(start)]);
    frame(&mut h, vec![pointer::press(start)]);
    frame(&mut h, vec![pointer::moved(end)]);
    frame(&mut h, vec![pointer::release(end)]);
    frame(&mut h, Vec::new());
    let events = &h.host.borrow().events;
    assert!(events.contains(&Seen::Commit), "the host receives the release: {events:?}");
}

#[trial]
fn transform_box_shows_each_drag_proposal_in_the_same_frame() {
    let mut h = upright();
    let start = h.screen(Point::new(300.0, 220.0));
    frame(&mut h, vec![pointer::moved(start)]);
    frame(&mut h, vec![pointer::press(start)]);
    let mut previous = h.state();
    for delta in [Vec2::new(30.0, 21.0), Vec2::new(60.0, 42.0)] {
        frame(&mut h, vec![pointer::moved(start + delta)]);
        let host = h.host.borrow();
        assert_ne!(host.state, previous, "the drag changed the box");
        assert_eq!(host.shown, Some(host.state), "the reported preview follows this frame's edit");
        previous = host.state;
    }
}

/// A frame egui runs twice reports each move of a drag once: its second pass proposes the box the first did, and an
/// equal proposal reports no `Update` again, so a host that applies each `Update` (a text layer's box) applies it once
/// per move.
#[trial]
fn a_frame_run_twice_reports_each_move_of_a_drag_once() {
    let mut h = harness(BoxState::from_rect(RECT), |config| config.text_frame = true);
    let (start, mid, end) = (h.screen(Point::new(200.0, 220.0)), h.screen(Point::new(200.0, 250.0)), h.screen(Point::new(200.0, 280.0)));
    frame(&mut h, vec![pointer::moved(start)]);
    frame(&mut h, vec![pointer::press(start)]);
    h.config.borrow_mut().twice = true;
    h.host.borrow_mut().events.clear();
    frame(&mut h, vec![pointer::moved(mid)]);
    assert_eq!(h.fixture.passes(), 2, "the frame ran twice");
    frame(&mut h, vec![pointer::moved(end)]);
    frame(&mut h, Vec::new());
    let events = h.host.borrow().events.clone();
    let updates = events.iter().filter(|seen| **seen == Seen::Update).count();
    assert_eq!(updates, 2, "two moves report two updates, a held frame none: {events:?}");
    assert!((h.state().quad[2].y - 280.0).abs() < 0.01, "the last move reached the host");
}

#[trial]
fn a_scale_drag_reads_its_size_in_the_ruler_unit_and_percent_only_in_percent_rulers() {
    // A corner drag from 200 x 140 to 300 x 210 document units; the box follows the pointer.
    let held = |ruler: RulerText| {
        let mut h = harness(BoxState::from_rect(RECT), |config| {
            config.rules = free_rules();
            config.rulers = Some(ruler);
        });
        let start = h.screen(Point::new(300.0, 220.0));
        frame(&mut h, vec![pointer::moved(start)]);
        frame(&mut h, vec![pointer::press(start)]);
        frame(&mut h, vec![pointer::moved(start + by(50.0, 35.0))]);
        frame(&mut h, vec![pointer::moved(start + by(100.0, 70.0))]);
        h.fixture.texts().iter().map(|run| run.text.clone()).collect::<Vec<_>>()
    };
    // The readout paints each row as the label's run and then the value's run.
    let value_after = |texts: &[String], label: &str| -> String {
        let at = texts.iter().position(|text| text == label).unwrap_or_else(|| panic!("no {label:?} row: {texts:?}"));
        texts.get(at + 1).cloned().unwrap_or_default()
    };
    let inches = RulerText::new(RulerUnits::new(0.01, Ticks::decimal(false)), UnitKind::Inches);
    let texts = held(inches);
    let (width, height) = (value_after(&texts, "W:"), value_after(&texts, "H:"));
    assert!(width.contains("3.0"), "the width in inches: {width:?} in {texts:?}");
    assert!(height.contains("2.1"), "the height in inches: {height:?} in {texts:?}");
    assert!(!texts.iter().any(|text| text.contains('%')), "no percent in an inch ruler: {texts:?}");

    let percent = RulerText::new(RulerUnits::pixels(), UnitKind::Percent);
    let texts = held(percent);
    let width = value_after(&texts, "W:");
    assert!(width.contains("150.0") && width.contains('%'), "the scale in percent: {width:?} in {texts:?}");
}

/// A skew, distort or perspective drag has one row, the skew angle behind an icon, and follows the pointer.
#[trial]
fn a_drag_that_leans_the_box_reads_its_skew_angle() {
    let cases = [
        (TransformMode::Skew, Point::new(200.0, 80.0), (28.0, 0.0), "-11.3°"),
        (TransformMode::Distort, Point::new(100.0, 80.0), (28.0, 14.0), "0.0°"),
        (TransformMode::Perspective, Point::new(100.0, 80.0), (28.0, 0.0), "11.3°"),
    ];
    for (mode, from, (dx, dy), want) in cases {
        let mut h = harness(BoxState::from_rect(RECT), |config| config.rules.mode = mode);
        let start = h.screen(from);
        frame(&mut h, vec![pointer::moved(start)]);
        frame(&mut h, vec![pointer::press(start)]);
        // The decimal mark is the system's.
        let texts = |h: &Harness| h.fixture.texts().iter().map(|run| run.text.replace(',', ".")).collect::<Vec<_>>();
        frame(&mut h, vec![pointer::moved(start + by(dx / 2.0, dy / 2.0))]);
        let halfway = texts(&h);
        frame(&mut h, vec![pointer::moved(start + by(dx, dy))]);
        let shown = texts(&h);
        assert_eq!(shown, [want], "{mode:?}");
        assert_eq!(halfway != shown, want != "0.0°", "{mode:?} is live: {halfway:?}");
    }
}

/// Under `BoxReadout::Compact` a move reads as arrows with whole pixels, or with the digits of another ruler unit, and
/// the box keeps its fractions.
#[trial]
fn a_compact_readout_of_a_move_shows_arrows_and_whole_pixels_only_in_pixel_rulers() {
    let held = |ruler: RulerText, delta: Vec2| {
        let mut h = harness(BoxState::from_rect(RECT), |config| config.rulers = Some(ruler));
        h.fixture.root_value(BoxReadout::Compact);
        let start = h.screen(Point::new(150.0, 120.0));
        frame(&mut h, vec![pointer::moved(start)]);
        frame(&mut h, vec![pointer::press(start)]);
        frame(&mut h, vec![pointer::moved(start + delta / 2.0)]);
        frame(&mut h, vec![pointer::moved(start + delta)]);
        let texts: Vec<String> = h.fixture.texts().iter().map(|run| run.text.clone()).collect();
        let after = |arrow: &str| texts.iter().position(|text| text == arrow).and_then(|at| texts.get(at + 1)).cloned();
        let rows = ["←", "→", "↑", "↓"].map(after);
        (rows, h.state().quad[0] - RECT.origin())
    };
    let pixels = RulerText::new(RulerUnits::pixels(), UnitKind::Pixels);
    let ([left, right, up, down], moved) = held(pixels, by(-30.75, 20.25));
    assert_eq!((left.as_deref(), down.as_deref()), (Some("31 px"), Some("20 px")));
    assert_eq!((right, up), (None, None), "one arrow an axis");
    assert!((moved.x + 30.75).abs() < 0.01 && (moved.y - 20.25).abs() < 0.01, "the box is not rounded: {moved:?}");

    let ([left, right, up, _], _) = held(pixels, by(40.0, -0.25));
    assert_eq!((left, up), (None, None), "a distance that reads as zero has no direction back");
    assert_eq!(right.as_deref(), Some("40 px"));

    let inches = RulerText::new(RulerUnits::new(0.01, Ticks::decimal(false)), UnitKind::Inches);
    let ([left, ..], _) = held(inches, by(-150.0, 20.0));
    assert!(left.as_deref().is_some_and(|text| text.starts_with("1.5") && text.len() > "1.5 in".len()), "inches keep their digits: {left:?}");
}

/// The bubble of a rotate drag shows the Angle field's value: a distorted box is read from its longer bottom.
#[trial]
fn a_rotate_drag_of_a_distorted_box_reads_the_angle_fields_value() {
    let quad = [Point::new(100.0, 80.0), Point::new(300.0, 80.0), Point::new(360.0, 260.0), Point::new(100.0, 220.0)];
    let mut h = harness(BoxState::new(quad, Point::new(215.0, 160.0)), |config| config.zone = RotateZone::Handle);
    let grab = (1..80)
        .map(|up| Point::new(200.0, 80.0 - f64::from(up)))
        .filter(|&point| {
            hover(&mut h, point);
            h.host.borrow().hovered == Some(BoxPart::Outside)
        })
        .collect::<Vec<_>>();
    let at = h.screen(grab[grab.len() / 2]);
    frame(&mut h, vec![pointer::moved(at)]);
    frame(&mut h, vec![pointer::press(at)]);
    frame(&mut h, vec![pointer::moved(at + by(15.0, 0.0))]);
    frame(&mut h, vec![pointer::moved(at + by(30.0, 0.0))]);
    let texts: Vec<String> = h.fixture.texts().iter().map(|run| run.text.clone()).collect();
    let label = texts.iter().position(|text| text == "Angle:").unwrap_or_else(|| panic!("no angle row: {texts:?}"));
    let shown: f64 = texts[label + 1]
        .replace(',', ".")
        .chars()
        .filter(|c| c.is_ascii_digit() || matches!(c, '.' | '-'))
        .collect::<String>()
        .parse()
        .expect("a number");
    let state = h.state();
    let field = state.parts(RECT, 0.0).angle;
    assert!((field - state.angle()).abs() > 1.0, "the top edge turns another way: {state:?}");
    assert!((shown - field).abs() < 0.11, "the bubble shows {shown}, the field {field}");
}

#[trial]
fn the_whole_enlarged_overflow_handle_grabs_in_a_turned_view_and_a_short_box_keeps_its_middle_handles() {
    let turned = |state: BoxState| {
        harness(state, |config| {
            config.text_frame = true;
            config.overflow = true;
            config.rotation = 30.0;
        })
    };
    let mut h = turned(BoxState::from_rect(RECT));
    let corner = h.screen(Point::new(RECT.x1, RECT.y1));
    // The enlarged square is drawn upright on the screen: every part of it takes corner 2.
    for (dx, dy) in [(-5.0, -5.0), (5.0, -5.0), (-5.0, 5.0), (5.0, 5.0), (0.0, 0.0)] {
        frame(&mut h, vec![pointer::moved(corner + by(dx, dy))]);
        frame(&mut h, Vec::new());
        assert_eq!(h.host.borrow().hovered, Some(BoxPart::Corner(2)), "offset ({dx}, {dy}) on the enlarged handle");
    }

    let short = Rect::new(100.0, 80.0, 300.0, 90.0);
    let mut h = turned(BoxState::from_rect(short));
    hover(&mut h, Point::new(200.0, 80.0));
    assert_eq!(h.host.borrow().hovered, Some(BoxPart::Edge(0)), "the top middle handle of a short box");
    hover(&mut h, Point::new(200.0, 90.0));
    assert_eq!(h.host.borrow().hovered, Some(BoxPart::Edge(2)), "the bottom middle handle of a short box");
}

/// An overlay that offers only its move reach (the type tool's, 38 points): a press in the strip outside the frame is
/// held from the press and its drag moves the box; a press inside the frame, beside a handle or past the reach is
/// not the box's, so nothing is held and the box stays where it is.
#[trial]
fn a_move_only_overlay_takes_a_press_only_in_its_reach_and_moves_the_box() {
    let session = Rc::new(RefCell::new(TransformSession::<()>::new(RECT)));
    let view = Rc::new(RefCell::new(CanvasView::new(egui::Rect::NOTHING, Point::ZERO, 1.0)));
    let held = Rc::new(RefCell::new(Vec::new()));
    let (shown_session, shown_view, shown_held) = (Rc::clone(&session), Rc::clone(&view), Rc::clone(&held));
    let settings = TransformSettings::default();
    let mut fixture = Fixture::new(move |ui| {
        let room = ui.available_rect_before_wrap();
        let at = CanvasView::new(room, Point::new(f64::from(room.width()) / 2.0, f64::from(room.height()) / 2.0), 1.0);
        *shown_view.borrow_mut() = at;
        let shown = Canvas::new("Document").view(at).show(ui, |ui, body| {
            let session = shown_session.borrow();
            TransformOverlay::new("Type transform", &session, &settings).reach(TransformReach::MoveOnly { points: 38.0 }).show_at(ui, body.rect)
        });
        let Some(out) = shown.inner else { return };
        shown_held.borrow_mut().push(out.held);
        let mut session = shown_session.borrow_mut();
        for edit in out.edits {
            let edit: TransformEdit<()> = edit;
            session.apply(edit, 0.0);
        }
    });
    fixture.settle();
    let screen = |p: Point| view.borrow().to_screen(p);
    // Each pass's held part, from the press through the drag to the frame after the release.
    let mut drag = |from: Point, to: Point| {
        let (start, end) = (screen(from), screen(to));
        fixture.frame(vec![pointer::moved(start)]);
        held.borrow_mut().clear();
        fixture.frame(vec![pointer::press(start)]);
        let at_press = held.borrow().last().copied().flatten();
        fixture.frame(vec![pointer::moved(start + (end - start) * 0.5)]);
        fixture.frame(vec![pointer::moved(end)]);
        fixture.frame(vec![pointer::release(end)]);
        fixture.frame(Vec::new());
        let ever = held.borrow().iter().any(Option::is_some);
        (at_press, ever)
    };

    let untaken = [
        (Point::new(200.0, 150.0), "the inside"),
        (Point::new(RECT.x1 - 3.0, RECT.y1 - 3.0), "just inside a corner, where a handle would be"),
        (Point::new(RECT.x1 - 3.0, 150.0), "just inside a side's middle"),
        (Point::new(RECT.x1 + 60.0, 150.0), "past the reach"),
        (Point::new(RECT.x1 + 60.0, RECT.y1 + 60.0), "past a corner, where the box would rotate"),
        (Point::new(RECT.x1 + 30.0, RECT.y1 + 30.0), "diagonally off a corner, within the reach of each side's line but not of the corner"),
    ];
    for (at, what) in untaken {
        let before = session.borrow().quad();
        let (at_press, ever) = drag(at, Point::new(at.x + 30.0, at.y + 20.0));
        assert!(at_press.is_none() && !ever, "{what}: the box holds no press");
        assert_eq!(session.borrow().quad(), before, "{what}: the box stays");
    }

    // 24 points outside the right side: held from the press, and the drag translates the box.
    let size = |quad: [Point; 4]| (quad[1] - quad[0]).hypot() * (quad[3] - quad[0]).hypot();
    let before = session.borrow().quad();
    let (at_press, _) = drag(Point::new(RECT.x1 + 24.0, 150.0), Point::new(RECT.x1 + 54.0, 170.0));
    assert_eq!(at_press, Some(BoxPart::Inside), "the press in reach is held as a move before any movement");
    let after = session.borrow().quad();
    assert!(
        after[0].x > before[0].x + 1.0 && after[0].y > before[0].y + 1.0 && (size(after) - size(before)).abs() < 1e-6,
        "the box moves and keeps its size: {before:?} -> {after:?}"
    );

    // Within the reach of a corner, off both sides' ends: the round corner holds it.
    let corner = session.borrow().quad()[2];
    let (at_press, _) = drag(Point::new(corner.x + 20.0, corner.y + 20.0), Point::new(corner.x + 40.0, corner.y + 30.0));
    assert_eq!(at_press, Some(BoxPart::Inside), "a press within the reach of a corner moves the box");
}

/// A box that offers only its rotate reach (storytold/photocraft#33075): a drag from beside a side or off a corner turns
/// it about its centre and keeps its size, the pointer there says so, and a press inside, on a handle or past the reach
/// is not the box's.
#[trial]
fn a_rotate_only_reach_turns_the_box_from_beside_it() {
    let centre = RECT.center();
    let turned = |from: Point| {
        let mut h = harness(BoxState::from_rect(RECT), |config| config.reach = TransformReach::rotate_only(38.0));
        // A quarter turn about the centre.
        let to = Point::new(centre.x - (from.y - centre.y), centre.y + (from.x - centre.x));
        drag(&mut h, from, to);
        h.state().quad
    };
    let start = BoxState::from_rect(RECT).quad;
    for from in [Point::new(RECT.x1 + 20.0, centre.y), Point::new(centre.x, RECT.y1 + 20.0), Point::new(RECT.x1 + 15.0, RECT.y1 + 15.0)] {
        for (now, was) in turned(from).iter().zip(start) {
            let want = Point::new(centre.x - (was.y - centre.y), centre.y + (was.x - centre.x));
            assert!((*now - want).hypot() < 0.5, "from {from:?}: {now:?}, a quarter turn is {want:?}");
        }
    }
    for from in [Point::new(centre.x + 20.0, centre.y), Point::new(RECT.x1 - 3.0, RECT.y1 - 3.0), Point::new(RECT.x1 + 60.0, centre.y)] {
        assert_eq!(turned(from), start, "from {from:?}: not the box's");
    }
    // A rotate zone narrower than the strips does not cut them short: the strips are the reach.
    let mut h = harness(BoxState::from_rect(RECT), |config| {
        config.reach = TransformReach::rotate_only(38.0);
        config.zone = RotateZone::border(5.0);
    });
    let from = Point::new(RECT.x1 + 20.0, centre.y);
    let (_, pointer) = hovered_cursor(&mut h, from);
    assert!(turns(&pointer), "the pointer beyond a narrow rotate zone says the strip turns the box: {pointer:?}");
    drag(&mut h, from, Point::new(centre.x - (from.y - centre.y), centre.y + (from.x - centre.x)));
    assert_ne!(h.state().quad, start, "a press beyond a narrow rotate zone still turns the box");
    // Strips narrower than the pointer's hit target keep to their reach: a press just outside the frame turns the box,
    // while one just inside it (the text under the strip) and one just past the reach are not the box's.
    let narrow = |from: Point| {
        let mut h = harness(BoxState::from_rect(RECT), |config| config.reach = TransformReach::rotate_only(4.0));
        drag(&mut h, from, Point::new(centre.x - (from.y - centre.y), centre.y + (from.x - centre.x)));
        h.state().quad
    };
    assert_ne!(narrow(Point::new(RECT.x1 + 2.0, centre.y)), start, "a press within a narrow strip turns the box");
    for from in [Point::new(RECT.x1 - 3.0, centre.y), Point::new(RECT.x1 + 10.0, centre.y)] {
        assert_eq!(narrow(from), start, "from {from:?}: inside the frame or past a narrow reach is not the box's");
    }
    let (mut fixture, view) = overlay(TransformSession::new(RECT), TransformReach::rotate_only(38.0), true);
    assert!(turns(&overlay_cursor(&mut fixture, &view, NEAR, egui::Modifiers::NONE)));
    // Far from a corner the rotate zone's policy shows, as over the plain outside: Outside offers Alias there, though
    // a drag on the strip still turns the box.
    let mid = overlay_cursor(&mut fixture, &view, Point::new(RECT.x1 + 20.0, centre.y), egui::Modifiers::NONE);
    assert_eq!(mid, Some(Cursor::System(CursorIcon::Alias)), "mid-strip under RotateZone::Outside");
}

/// The snap lines of a session box drag reach the tool host through `TransformTool`, as the crop frame's do: the host
/// reports them while a snapped corner drag runs and none once it ends.
#[trial]
fn the_session_boxs_snap_lines_reach_the_tool_host() {
    use craft_draw::ui::transform::TransformTool;
    use craft_ui::canvas::{ToolHost, tool_pass};
    let session = Rc::new(RefCell::new(TransformSession::<()>::new(RECT)));
    let view = Rc::new(RefCell::new(CanvasView::new(egui::Rect::NOTHING, Point::ZERO, 1.0)));
    let lines = Rc::new(RefCell::new(Vec::new()));
    let (shown_session, shown_view, shown_lines) = (Rc::clone(&session), Rc::clone(&view), Rc::clone(&lines));
    let mut targets = SnapTargets::new();
    for x in SNAP_XS {
        targets.add(SnapTarget::new(craft_behavior::Axis::Y, x, SnapKind::Guide));
    }
    let snap = Snap::new(Arc::new(targets), SnapOptions::default());
    let settings = TransformSettings::default();
    let mut fixture = Fixture::new(move |ui| {
        let room = ui.available_rect_before_wrap();
        let at = CanvasView::new(room, Point::new(f64::from(room.width()) / 2.0, f64::from(room.height()) / 2.0), 1.0);
        *shown_view.borrow_mut() = at;
        let mut response = None;
        let canvas = Canvas::new("Document").view(at).snap(snap.clone()).show(ui, |ui, body| {
            let session = shown_session.borrow();
            let shown = TransformOverlay::new("Free Transform", &session, &settings).show_at(ui, body.rect);
            if let Some(pass) = tool_pass(&body.env) {
                let mut tool = TransformTool::new(&session, shown.snapped.clone());
                response = Some(ToolHost::new().run(ui, &pass, &mut tool));
            }
            shown
        });
        let Some(shown) = canvas.inner else { return };
        shown_lines.borrow_mut().push(response.unwrap_or_default().snapped.len());
        let mut session = shown_session.borrow_mut();
        for edit in shown.edits {
            session.apply(edit, 0.0);
        }
    });
    fixture.settle();
    let from = view.borrow().to_screen(Point::new(300.0, 220.0));
    let mut step = |events: Vec<egui::Event>| {
        lines.borrow_mut().clear();
        fixture.frame(events);
        lines.borrow().iter().copied().max().unwrap_or(0)
    };
    step(vec![pointer::moved(from)]);
    step(vec![pointer::press(from)]);
    step(vec![pointer::moved(from + by(4.0, 0.0))]);
    assert!(step(vec![pointer::moved(from + by(7.0, 0.0))]) > 0, "the corner snapped to x 310: the host reports the line");
    step(vec![pointer::release(from + by(7.0, 0.0))]);
    assert_eq!(step(Vec::new()), 0, "the lines end with the drag");
}

/// The shapes of the frame in which a box shown straight in a canvas body has its corner dragged onto a layer edge at
/// x 310, with the canvas's smart guides `smart` on or off and the app's `lines`; no host draws the lines.
fn shapes_of_a_snapped_corner(smart: bool, lines: BoxSnapLines) -> usize {
    let state = Rc::new(RefCell::new(BoxState::from_rect(RECT)));
    let view = Rc::new(RefCell::new(CanvasView::new(egui::Rect::NOTHING, Point::ZERO, 1.0)));
    let snapped = Rc::new(Cell::new(0));
    let (shown_state, shown_view, seen) = (Rc::clone(&state), Rc::clone(&view), Rc::clone(&snapped));
    let mut targets = SnapTargets::new();
    targets.add(SnapTarget::new(craft_behavior::Axis::Y, 310.0, SnapKind::LayerEdge));
    let mut options = SnapOptions::default();
    options.smart_guides = smart;
    let snap = Snap::new(Arc::new(targets), options);
    let mut fixture = Fixture::new(move |ui| {
        let room = ui.available_rect_before_wrap();
        let at = CanvasView::new(room, Point::new(f64::from(room.width()) / 2.0, f64::from(room.height()) / 2.0), 1.0);
        *shown_view.borrow_mut() = at;
        let mut state = shown_state.borrow_mut();
        let canvas = Canvas::new("Document")
            .view(at)
            .snap(snap.clone())
            .show(ui, |ui, body| TransformBox::new("Box", Bind::bound(&mut *state), RECT, 0.0).show_at(ui, body.rect));
        if let Some(out) = canvas.inner {
            seen.set(seen.get().max(out.snapped.len()));
        }
    });
    fixture.root_value(lines).settle();
    let from = view.borrow().to_screen(Point::new(300.0, 220.0));
    fixture.frame(vec![pointer::moved(from)]);
    fixture.frame(vec![pointer::press(from)]);
    fixture.frame(vec![pointer::moved(from + by(4.0, 0.0))]);
    snapped.set(0);
    let shapes = fixture.frame_shapes_with(vec![pointer::moved(from + by(7.0, 0.0))]).len();
    assert!(snapped.get() > 0, "the corner snapped to the layer edge");
    fixture.frame(vec![pointer::release(from + by(7.0, 0.0))]);
    shapes
}

/// Under `BoxSnapLines::Canvas` a box shown straight in a canvas body hands the lines it snaps to to the canvas, which
/// draws them over the body while its smart guides are on.
#[trial]
fn the_canvas_draws_the_lines_a_body_box_snaps_to() {
    let (on, off) = (shapes_of_a_snapped_corner(true, BoxSnapLines::Canvas), shapes_of_a_snapped_corner(false, BoxSnapLines::Canvas));
    assert!(on > off, "the smart line is drawn only with smart guides on");
}

/// By default the lines a body box snaps to are the host's to draw: the canvas draws none, smart guides on or off.
#[trial]
fn by_default_the_canvas_leaves_a_body_boxs_snap_lines_to_the_host() {
    let (on, off) = (shapes_of_a_snapped_corner(true, BoxSnapLines::Host), shapes_of_a_snapped_corner(false, BoxSnapLines::Host));
    assert_eq!(on, off, "the canvas draws no snap line of the box");
}

/// The Ellipse tool's centre mark is drawn only: whatever a press at the middle of the box took without it, it takes
/// with it (the tool's with the inside off, the move with it on).
#[trial]
fn the_centre_mark_takes_no_press() {
    let middle = Point::new(200.0, 150.0);
    for inside_moves in [false, true] {
        let mut hovered = Vec::new();
        for centre_mark in [false, true] {
            let mut h = harness(BoxState::from_rect(RECT), |config| {
                config.reference_point = false;
                config.inside_moves = inside_moves;
                config.centre_mark = centre_mark;
            });
            hover(&mut h, middle);
            hovered.push(h.host.borrow().hovered);
        }
        assert_eq!(hovered[0], hovered[1], "inside moves {inside_moves}: the mark changes nothing a press there takes");
    }
}

/// A live line's controls: only its two ends take a press, each as the box handle it points to, so an end drag scales
/// the box from the other end. The hidden handles, the inside, the midpoint widget, the outside and the squares on an
/// arrowhead box's sides take none.
#[trial]
fn a_live_line_takes_a_press_only_at_its_ends_and_an_end_drag_scales_from_the_other_end() {
    // The line runs from the box's bottom left corner to its top right one.
    let (from, to) = (Point::new(RECT.x0, RECT.y1), Point::new(RECT.x1, RECT.y0));
    let line = LineLook::new(from, to);
    let mut h = harness(BoxState::from_rect(RECT), |config| {
        config.rules = free_rules();
        config.reference_point = false;
        config.zone = RotateZone::Band;
        config.line = Some(line);
    });
    hover(&mut h, to);
    assert_eq!(h.host.borrow().hovered, Some(BoxPart::Corner(1)), "the end at the top right stands for that corner");
    hover(&mut h, from);
    assert_eq!(h.host.borrow().hovered, Some(BoxPart::Corner(3)), "the end at the bottom left stands for that corner");
    let untaken = [
        (Point::new(RECT.x0, RECT.y0), "the hidden top left corner"),
        (Point::new(RECT.x1, RECT.y1), "the hidden bottom right corner"),
        (Point::new(200.0, RECT.y0), "the hidden top edge"),
        (from.midpoint(to), "the midpoint widget"),
        (Point::new(150.0, 190.0), "the inside"),
        (Point::new(RECT.x1 + 40.0, RECT.y1 + 40.0), "the outside"),
    ];
    for (at, what) in untaken {
        hover(&mut h, at);
        assert_eq!(h.host.borrow().hovered, None, "{what} takes no press");
    }
    drag(&mut h, to, to + kurbo_vec(20.0, -10.0));
    let quad = h.state().quad;
    assert!((quad[1].x - (RECT.x1 + 20.0)).abs() < 1e-6 && (quad[1].y - (RECT.y0 - 10.0)).abs() < 1e-6, "the dragged corner follows: {quad:?}");
    assert!((quad[3].x - RECT.x0).abs() < 1e-6 && (quad[3].y - RECT.y1).abs() < 1e-6, "the other end's corner stays: {quad:?}");
    assert_eq!(h.host.borrow().events.first(), Some(&Seen::Begin));
    assert_eq!(h.host.borrow().events.last(), Some(&Seen::Commit));

    // With an arrowhead, the box along the segment holds the line 10 units each side and 15 past each end.
    let length = from.distance(to);
    let (u, n) = ((to - from) / length, kurbo_vec(-(to.y - from.y) / length, (to.x - from.x) / length));
    let outline = [from - u * 15.0 - n * 10.0, to + u * 15.0 - n * 10.0, to + u * 15.0 + n * 10.0, from - u * 15.0 + n * 10.0];
    let mut h = harness(BoxState::from_rect(RECT), |config| {
        config.rules = free_rules();
        config.reference_point = false;
        config.zone = RotateZone::Band;
        config.line = Some(line.with_outline(Some(outline)));
    });
    hover(&mut h, to);
    assert_eq!(h.host.borrow().hovered, Some(BoxPart::Corner(1)), "the ends still take a press");
    for side in [outline[0].midpoint(outline[1]), outline[2].midpoint(outline[3])] {
        hover(&mut h, side);
        assert_eq!(h.host.borrow().hovered, None, "the square on the side at {side:?} takes no press");
    }
}

/// A press on the rotate band at any corner keeps rotating when the box it began on hands the drag to a box that
/// takes the whole outside (the Move tool's controls opening Free Transform): both declare the outside near corner
/// `i` under one part.
#[trial]
fn a_band_press_at_any_corner_rotates_after_the_hand_off_to_the_whole_outside() {
    for corner in 0..4usize {
        let mut h = harness(BoxState::from_rect(RECT), |config| {
            config.zone = RotateZone::Band;
            config.inside_moves = false;
            config.reference_point = false;
        });
        let quad = h.state().quad;
        let centre = quad[0].midpoint(quad[2]);
        let out = (quad[corner] - centre).normalize() * 14.0;
        let start = h.screen(quad[corner] + out);
        frame(&mut h, vec![pointer::moved(start)]);
        frame(&mut h, vec![pointer::press(start)]);
        {
            let mut config = h.config.borrow_mut();
            config.zone = RotateZone::Outside;
            config.inside_moves = true;
            config.reference_point = true;
        }
        let turn = by(-(start.y - h.screen(centre).y), start.x - h.screen(centre).x).normalized() * 30.0;
        frame(&mut h, vec![pointer::moved(start + turn * 0.5)]);
        frame(&mut h, vec![pointer::moved(start + turn)]);
        frame(&mut h, vec![pointer::release(start + turn)]);
        frame(&mut h, Vec::new());
        let turned = h.state().quad;
        assert!((turned[1].y - turned[0].y).abs() > 1.0, "corner {corner}: the box turns after the hand-off: {turned:?}");
        assert_eq!(h.host.borrow().events.last(), Some(&Seen::Commit), "corner {corner}");
    }
}

/// A border zone rotates only near the box's sides; further out the press is the box's and does nothing.
#[trial]
fn a_border_zone_rotates_only_within_its_reach_of_the_sides() {
    let press_and_turn = |h: &mut Harness, start: Pos2| {
        let centre = h.screen(RECT.center());
        let turn = by(-(start.y - centre.y), start.x - centre.x).normalized() * 30.0;
        frame(h, vec![pointer::moved(start)]);
        frame(h, vec![pointer::press(start)]);
        frame(h, vec![pointer::moved(start + turn * 0.5)]);
        frame(h, vec![pointer::moved(start + turn)]);
        frame(h, vec![pointer::release(start + turn)]);
        frame(h, Vec::new());
    };
    let side = |h: &Harness| h.screen(Point::new(RECT.x1, RECT.center().y));

    let mut near = harness(BoxState::from_rect(RECT), |config| config.zone = RotateZone::border(28.0));
    let start = side(&near) + by(14.0, 0.0);
    press_and_turn(&mut near, start);
    let turned = near.state().quad;
    assert!((turned[1].y - turned[0].y).abs() > 1.0, "a press within the reach turns the box: {turned:?}");
    assert_eq!(near.host.borrow().events.last(), Some(&Seen::Commit));

    let mut far = harness(BoxState::from_rect(RECT), |config| config.zone = RotateZone::border(28.0));
    let start = side(&far) + by(60.0, 0.0);
    press_and_turn(&mut far, start);
    assert!(far.host.borrow().events.is_empty(), "a press past the reach turns nothing: {:?}", far.host.borrow().events);
    assert_eq!(far.state(), BoxState::from_rect(RECT));
    frame(&mut far, vec![pointer::press(start)]);
    frame(&mut far, vec![pointer::release(start)]);
    frame(&mut far, Vec::new());
    assert_eq!(far.host.borrow().applied, 0, "a click past the reach applies nothing");
}

/// A rotate pointer reach measures the outside from the box's upright screen bounds along each axis, for a level box
/// and a turned one alike: the rotate pointer within the reach, the arrow beyond it, and the rotate pointer at any
/// distance while Ctrl or Shift is held, the arrow again once the key is let go (photocraft#19616).
#[trial]
fn a_rotate_pointer_reach_measures_from_the_upright_bounds_and_ctrl_or_shift_extend_it() {
    use craft_behavior::{Cursor, CursorIcon, PaintedCursor};
    let cursor_at = |h: &mut Harness, at: Pos2, mods: Modifiers| {
        h.fixture.hold(mods);
        frame(h, vec![pointer::moved(at)]);
        frame(h, Vec::new());
        craft_ui::runtime::cursor::current(h.fixture.ctx())
    };
    let turns = |cursor: &Option<Cursor>| matches!(cursor, Some(Cursor::Painted(PaintedCursor::Turn { .. })));
    let arrow = Some(Cursor::from(CursorIcon::Default));
    let level = BoxState::from_rect(RECT);
    for state in [level, level.turned_about_pivot(18.4f64.to_radians())] {
        let mut h = harness(state, |config| config.pointer_reach = Some(BoundsReach::new(200.0)));
        h.fixture.room(Vec2::new(1200.0, 1000.0));
        frame(&mut h, Vec::new());
        let corners = state.quad.map(|corner| h.screen(corner));
        let right = corners.iter().map(|c| c.x).fold(f32::MIN, f32::max);
        let bottom = corners.iter().map(|c| c.y).fold(f32::MIN, f32::max);
        let middle = corners.iter().map(|c| c.y).sum::<f32>() / 4.0;
        let (near, far) = (Pos2::new(right + 150.0, middle), Pos2::new(right + 250.0, middle));

        assert!(turns(&cursor_at(&mut h, near, Modifiers::NONE)), "150 right of the bounds of {:?} turns", state.quad);
        assert_eq!(cursor_at(&mut h, far, Modifiers::NONE), arrow, "250 right of the bounds of {:?} is the arrow", state.quad);
        // Beyond the bounds' corner on both axes, more than the reach from the box in a straight line, but within it
        // along each axis.
        let diagonal = Pos2::new(right + 150.0, bottom + 150.0);
        assert!(turns(&cursor_at(&mut h, diagonal, Modifiers::NONE)), "within the reach along x and y of {:?} turns", state.quad);
        assert_eq!(cursor_at(&mut h, Pos2::new(right + 210.0, bottom + 100.0), Modifiers::NONE), arrow, "past the reach along x");

        for key in [Modifiers::COMMAND, Modifiers::SHIFT] {
            assert!(turns(&cursor_at(&mut h, far, key)), "{key:?} held, 250 right of {:?} turns", state.quad);
            // The key let go with the pointer still: the arrow again.
            h.fixture.hold(Modifiers::NONE);
            frame(&mut h, Vec::new());
            frame(&mut h, Vec::new());
            assert_eq!(craft_ui::runtime::cursor::current(h.fixture.ctx()), arrow, "{key:?} let go");
        }
    }
}

/// A level line's ends stand for the side handles they point to.
#[trial]
fn a_level_live_lines_ends_stand_for_the_sides() {
    let (from, to) = (Point::new(RECT.x0, 150.0), Point::new(RECT.x1, 150.0));
    let mut h = harness(BoxState::from_rect(RECT), |config| {
        config.rules = free_rules();
        config.reference_point = false;
        config.zone = RotateZone::Band;
        config.line = Some(LineLook::new(from, to));
    });
    hover(&mut h, to);
    assert_eq!(h.host.borrow().hovered, Some(BoxPart::Edge(1)));
    hover(&mut h, from);
    assert_eq!(h.host.borrow().hovered, Some(BoxPart::Edge(3)));
}

fn kurbo_vec(x: f64, y: f64) -> craft_behavior::kurbo::Vec2 {
    craft_behavior::kurbo::Vec2::new(x, y)
}

/// How far the box's first corner moved from where `RECT` puts it, in screen points (the view is upright at scale 1).
fn moved_by(h: &Harness) -> Vec2 {
    let corner = h.state().quad[0];
    by((corner.x - RECT.x0) as f32, (corner.y - RECT.y0) as f32)
}

#[trial]
fn the_box_moves_from_the_first_pointer_move_after_the_press_and_keeps_up_with_no_jump() {
    let mut h = upright();
    let slop = craft_ui::testing::input::slop(h.fixture.ctx());
    // Inside, away from the reference point at the box's centre.
    let from = h.screen(Point::new(150.0, 120.0));
    frame(&mut h, vec![pointer::moved(from)]);
    frame(&mut h, vec![pointer::press(from)]);
    frame(&mut h, Vec::new());
    assert!(h.host.borrow().events.is_empty(), "a press alone moves nothing: {:?}", h.host.borrow().events);
    // One step per frame, a third of the slop each, through the slop and past it.
    for step in 1..=9 {
        let offset = by(slop / 3.0 * step as f32, slop / 6.0 * step as f32);
        frame(&mut h, vec![pointer::moved(from + offset)]);
        assert!((moved_by(&h) - offset).length() < 1e-3, "step {step}: the box keeps the pointer's offset {offset:?}, moved {:?}", moved_by(&h));
    }
    let end = from + by(slop * 3.0, slop * 1.5);
    frame(&mut h, vec![pointer::release(end)]);
    frame(&mut h, Vec::new());
    let events = h.host.borrow().events.clone();
    assert_eq!(events.iter().filter(|seen| **seen == Seen::Begin).count(), 1, "one gesture: {events:?}");
    assert_eq!(events.iter().filter(|seen| **seen == Seen::Commit).count(), 1, "one commit: {events:?}");

    // A move inside the slop and a release there still commit the move the user saw.
    let mut h = upright();
    let from = h.screen(Point::new(150.0, 120.0));
    frame(&mut h, vec![pointer::moved(from)]);
    frame(&mut h, vec![pointer::press(from)]);
    frame(&mut h, vec![pointer::moved(from + by(slop / 2.0, 0.0))]);
    frame(&mut h, vec![pointer::release(from + by(slop / 2.0, 0.0))]);
    frame(&mut h, Vec::new());
    assert!((moved_by(&h) - by(slop / 2.0, 0.0)).length() < 1e-3, "the box stays where it followed to: {:?}", moved_by(&h));
    assert_eq!(h.host.borrow().events.last(), Some(&Seen::Commit), "{:?}", h.host.borrow().events);
}

#[trial]
fn a_click_on_the_box_moves_nothing_and_a_jittery_click_outside_applies_the_box_as_it_was() {
    let mut h = upright();
    let slop = craft_ui::testing::input::slop(h.fixture.ctx());
    let inside = h.screen(Point::new(150.0, 120.0));
    frame(&mut h, vec![pointer::moved(inside)]);
    frame(&mut h, vec![pointer::press(inside)]);
    frame(&mut h, vec![pointer::release(inside)]);
    frame(&mut h, Vec::new());
    assert!(h.host.borrow().events.is_empty(), "a click on the box proposes nothing: {:?}", h.host.borrow().events);
    assert_eq!(h.state(), BoxState::from_rect(RECT));

    let outside = h.screen(Point::new(340.0, 260.0));
    frame(&mut h, vec![pointer::moved(outside)]);
    frame(&mut h, vec![pointer::press(outside)]);
    frame(&mut h, vec![pointer::moved(outside + by(slop / 2.0, slop / 3.0))]);
    frame(&mut h, vec![pointer::release(outside + by(slop / 2.0, slop / 3.0))]);
    frame(&mut h, Vec::new());
    assert!(h.host.borrow().events.is_empty(), "a jittery click outside turns nothing: {:?}", h.host.borrow().events);
    assert_eq!(h.state(), BoxState::from_rect(RECT), "the box stays as it was");
    assert_eq!(h.host.borrow().applied, 1, "the click outside applies");
}

#[trial]
fn where_the_mode_keeps_the_outside_from_rotating_a_drag_there_changes_nothing_and_a_click_still_applies() {
    for (name, rules) in [
        ("Scale", BoxRules::in_mode(TransformMode::Scale)),
        ("Skew", BoxRules::in_mode(TransformMode::Skew)),
        ("Distort", BoxRules::in_mode(TransformMode::Distort)),
    ] {
        let mut h = harness(BoxState::from_rect(RECT), |config| config.rules = rules);
        drag(&mut h, Point::new(340.0, 260.0), Point::new(200.0, 300.0));
        assert_eq!(h.state(), BoxState::from_rect(RECT), "{name}: a drag outside leaves the box as it was");
        assert_eq!(h.host.borrow().applied, 0, "{name}: a drag outside applies nothing");
        let outside = h.screen(Point::new(340.0, 260.0));
        frame(&mut h, vec![pointer::press(outside)]);
        frame(&mut h, vec![pointer::release(outside)]);
        frame(&mut h, Vec::new());
        assert_eq!(h.state(), BoxState::from_rect(RECT), "{name}: the click moves nothing");
        assert_eq!(h.host.borrow().applied, 1, "{name}: the click outside applies the box");
    }
}

#[trial]
fn inside_click_reports_press_point_but_drag_does_not() {
    let mut h = upright();
    let point = Point::new(150.0, 120.0);
    let inside = h.screen(point);
    frame(&mut h, vec![pointer::moved(inside)]);
    frame(&mut h, vec![pointer::press(inside)]);
    frame(&mut h, vec![pointer::release(inside)]);
    assert_eq!(h.host.borrow().clicks, vec![(BoxPart::Inside, point)]);
    frame(&mut h, vec![pointer::press(inside)]);
    frame(&mut h, vec![pointer::moved(inside + by(40.0, 0.0))]);
    frame(&mut h, vec![pointer::release(inside + by(40.0, 0.0))]);
    assert_eq!(h.host.borrow().clicks, vec![(BoxPart::Inside, point)], "a drag reports no click");
    let mut jitter = upright();
    let at = jitter.screen(point);
    let slop = craft_ui::testing::input::slop(jitter.fixture.ctx());
    frame(&mut jitter, vec![pointer::moved(at)]);
    frame(&mut jitter, vec![pointer::press(at)]);
    frame(&mut jitter, vec![pointer::moved(at + by(slop / 3.0, 0.0))]);
    frame(&mut jitter, vec![pointer::release(at + by(slop / 3.0, 0.0))]);
    assert_eq!(jitter.host.borrow().clicks, vec![(BoxPart::Inside, point)], "a release within slop reports the press point");
}

#[trial]
fn a_grip_click_reports_its_press_point() {
    let mut h = upright();
    let point = Point::new(RECT.x0, RECT.y0);
    let at = h.screen(point);
    frame(&mut h, vec![pointer::moved(at)]);
    frame(&mut h, vec![pointer::press(at)]);
    frame(&mut h, vec![pointer::release(at)]);
    assert_eq!(h.host.borrow().clicks, vec![(BoxPart::Corner(0), point)]);
    let edge = Point::new((RECT.x0 + RECT.x1) / 2.0, RECT.y0);
    let at = h.screen(edge);
    frame(&mut h, vec![pointer::moved(at)]);
    frame(&mut h, vec![pointer::press(at)]);
    frame(&mut h, vec![pointer::release(at)]);
    assert_eq!(h.host.borrow().clicks, vec![(BoxPart::Corner(0), point), (BoxPart::Edge(0), edge)]);
}

// A double click inside whose presses wobble within the slop and come back applies the box as it was: the wobble the
// box followed is cancelled, never committed as a move before the apply.
#[trial]
fn a_jittery_double_click_inside_applies_with_no_move_committed() {
    let mut h = upright();
    let slop = craft_ui::testing::input::slop(h.fixture.ctx());
    let inside = h.screen(Point::new(150.0, 120.0));
    frame(&mut h, vec![pointer::moved(inside)]);
    for _ in 0..2 {
        frame(&mut h, vec![pointer::press(inside)]);
        frame(&mut h, vec![pointer::moved(inside + by(slop / 3.0, slop / 4.0))]);
        frame(&mut h, vec![pointer::moved(inside)]);
        frame(&mut h, vec![pointer::release(inside)]);
    }
    frame(&mut h, Vec::new());
    let events = h.host.borrow().events.clone();
    assert!(events.contains(&Seen::Begin), "the box followed the wobble: {events:?}");
    assert!(!events.contains(&Seen::Commit), "no move is committed: {events:?}");
    assert_eq!(h.state(), BoxState::from_rect(RECT), "the box stays as it was");
    assert_eq!(h.host.borrow().applied, 1, "the double click applies");
}

/// A secondary click on the session's box opens the mode menu (its rows are on the page) and is the box's alone: the
/// tool host under it asks for no menu of its own. With the menu closed again, a secondary click away from the box
/// opens none.
#[trial]
fn a_secondary_click_on_the_box_opens_the_mode_menu() {
    use craft_draw::ui::transform::TransformTool;
    use craft_ui::canvas::{ToolHost, tool_pass};
    let session = TransformSession::<()>::new(RECT);
    let settings = TransformSettings::default();
    let view = Rc::new(RefCell::new(CanvasView::new(egui::Rect::NOTHING, Point::ZERO, 1.0)));
    let host_asked = Rc::new(Cell::new(false));
    let (shown_view, asked) = (Rc::clone(&view), Rc::clone(&host_asked));
    let mut fixture = Fixture::new(move |ui| {
        let room = ui.available_rect_before_wrap();
        let at = CanvasView::new(room, Point::new(f64::from(room.width()) / 2.0, f64::from(room.height()) / 2.0), 1.0);
        *shown_view.borrow_mut() = at;
        Canvas::new("Document").view(at).show(ui, |ui, body| {
            let shown = TransformOverlay::new("Free Transform", &session, &settings).show_at(ui, body.rect);
            if let Some(pass) = tool_pass(&body.env) {
                let mut tool = TransformTool::new(&session, shown.snapped.clone());
                asked.set(asked.get() || ToolHost::new().run(ui, &pass, &mut tool).context.is_some());
            }
        });
    });
    fixture.settle();
    let right_click = |fixture: &mut Fixture, at: Pos2| {
        fixture.frame(vec![pointer::moved(at)]);
        fixture.frame(vec![pointer::secondary(at, true)]);
        fixture.frame(vec![pointer::secondary(at, false)]);
        fixture.settle();
    };
    let screen = |p: Point| view.borrow().to_screen(p);

    right_click(&mut fixture, screen(Point::new(1000.0, 1000.0)));
    assert!(fixture.by_label("Distort").is_none(), "a secondary click away from the box opens no mode menu");

    host_asked.set(false);
    right_click(&mut fixture, screen(Point::new(200.0, 150.0)));
    assert!(fixture.by_label("Distort").is_some(), "a secondary click on the box opens the mode menu");
    assert!(!host_asked.get(), "the tool host under the box asks for no menu");
}

/// A drag from inside snaps the moved box's edges, not the pointer: the right edge lands on the guide at 310 while the
/// pointer stays far from both guides.
#[trial]
fn a_box_moved_from_inside_snaps_its_edges() {
    let mut h = harness(BoxState::from_rect(RECT), |config| config.snap = true);
    let from = h.screen(Point::new(130.0, 120.0));
    frame(&mut h, vec![pointer::moved(from)]);
    frame(&mut h, vec![pointer::press(from)]);
    frame(&mut h, vec![pointer::moved(from + by(4.0, 0.0))]);
    frame(&mut h, vec![pointer::moved(from + by(7.0, 0.0))]);
    assert_eq!(h.host.borrow().snapped, 1, "the right edge's line");
    frame(&mut h, vec![pointer::release(from + by(7.0, 0.0))]);
    let moved = h.state().quad[0].x - RECT.x0;
    assert!((moved - 10.0).abs() < 1e-6, "the box moved {moved}, its right edge onto 310");
}

/// With linked proportions, snapping one coordinate must put the corner itself on the target.
#[trial]
fn a_linked_corner_snaps_back_to_the_canvas_after_scaling_down() {
    let canvas = Rect::new(30.0, 30.0, 222.0, 158.0);
    let start = BoxState::from_rect(canvas);
    let small_corner = Point::new(174.0, 126.0);
    let targets = [
        SnapTarget::new(craft_behavior::Axis::Y, canvas.x1, SnapKind::Bounds),
        SnapTarget::new(craft_behavior::Axis::X, canvas.y1, SnapKind::Bounds),
    ];
    for (endpoint, lines) in [(Point::new(221.0, 150.0), 2), (Point::new(214.5, 157.5), 2), (Point::new(216.0, 152.0), 2)] {
        let mut h = harness(start, |config| {
            config.snap = true;
            config.targets = targets.to_vec();
        });
        let full_corner = start.quad[2];
        drag(&mut h, full_corner, small_corner);
        assert!(h.state().quad[2].distance(small_corner) < 1e-6);

        let from = h.screen(small_corner);
        let to = h.screen(endpoint);
        frame(&mut h, vec![pointer::moved(from)]);
        frame(&mut h, vec![pointer::press(from)]);
        frame(&mut h, vec![pointer::moved(from + (to - from) * 0.5)]);
        frame(&mut h, vec![pointer::moved(to)]);
        assert!(h.state().quad[2].distance(full_corner) < 1e-6, "{endpoint:?}: {:?}", h.state().quad);
        assert_eq!(h.host.borrow().snapped, lines);
        frame(&mut h, vec![pointer::release(to)]);
        assert!(h.state().quad[2].distance(full_corner) < 1e-6);
    }
}

/// Drags `corner` of a [`RECT`] box, held down, to `endpoint` with `targets` to snap to.
fn corner_held_at(corner: usize, endpoint: Point, mods: Mods, targets: Vec<SnapTarget>) -> Harness {
    let start = BoxState::from_rect(RECT);
    let mut h = harness(start, |config| {
        config.snap = true;
        config.mods = Some(mods);
        config.targets = targets;
    });
    let (from, to) = (h.screen(start.quad[corner]), h.screen(endpoint));
    frame(&mut h, vec![pointer::moved(from)]);
    frame(&mut h, vec![pointer::press(from)]);
    frame(&mut h, vec![pointer::moved(from + (to - from) * 0.5)]);
    frame(&mut h, vec![pointer::moved(to)]);
    h
}

/// The corner goes onto the line where the proportions put it, with the pointer itself beside the diagonal and out of
/// the line's reach.
#[trial]
fn a_linked_corner_puts_its_edge_on_the_one_line_in_reach() {
    let start = BoxState::from_rect(RECT);
    for corner in 0..4 {
        let (at, centre) = (start.quad[corner], start.pivot);
        let out = (at - centre) / (at - centre).hypot();
        let landing = centre + (at - centre) * 1.4;
        for along in [craft_behavior::Axis::Y, craft_behavior::Axis::X] {
            let vertical = along == craft_behavior::Axis::Y;
            let (position, slope) = if vertical { (landing.x, out.x.abs()) } else { (landing.y, out.y.abs()) };
            // Five units short of the line, and aside from the diagonal towards the side away from the line.
            let free = landing - out * (5.0 / slope);
            let mut aside = craft_behavior::kurbo::Vec2::new(-out.y, out.x) * 12.0;
            if (if vertical { aside.x * out.x } else { aside.y * out.y }) > 0.0 {
                aside = -aside;
            }
            for kind in [SnapKind::Grid, SnapKind::Guide, SnapKind::LayerEdge, SnapKind::Bounds] {
                for alt in [false, true] {
                    let mut target = SnapTarget::new(along, position, kind);
                    if kind == SnapKind::LayerEdge {
                        target.span = Some((0.0, 400.0));
                    }
                    let h = corner_held_at(corner, free + aside, Mods { alt, ..Mods::NONE }, vec![target]);
                    let case = format!("corner {corner}, {along:?}, {kind:?}, alt {alt}");
                    let quad = h.state().quad;
                    assert!(quad[corner].distance(landing) < 1e-6, "{case}: {quad:?}");
                    let (width, height) = (quad[0].distance(quad[1]), quad[1].distance(quad[2]));
                    assert!((width / height - RECT.width() / RECT.height()).abs() < 1e-6, "{case}: {quad:?}");
                    let opposite = (corner + 2) % 4;
                    let fixed = if alt { centre + (centre - landing) } else { start.quad[opposite] };
                    assert!(quad[opposite].distance(fixed) < 1e-6, "{case}: {quad:?}");
                    let host = h.host.borrow();
                    assert_eq!(host.snap_lines.len(), 1, "{case}");
                    assert_eq!((host.snap_lines[0].along, host.snap_lines[0].position), (along, position), "{case}");
                }
            }
        }
    }
}

/// With a line in reach on each axis whose crossing misses the diagonal, a linked corner takes the nearer line and shows
/// that one alone; an unlinked corner takes both.
#[trial]
fn a_linked_corner_takes_the_nearer_of_two_lines_and_an_unlinked_one_both() {
    let (x, y) = (340.0, 244.0);
    let targets = || vec![SnapTarget::new(craft_behavior::Axis::Y, x, SnapKind::Grid), SnapTarget::new(craft_behavior::Axis::X, y, SnapKind::Grid)];
    let on_diagonal = |x: f64| Point::new(x, RECT.y0 + (x - RECT.x0) * RECT.height() / RECT.width());
    for (endpoint, along) in [(on_diagonal(339.0), craft_behavior::Axis::Y), (on_diagonal(336.0), craft_behavior::Axis::X)] {
        let h = corner_held_at(2, endpoint, Mods::NONE, targets());
        let corner = h.state().quad[2];
        let off = if along == craft_behavior::Axis::Y { corner.x - x } else { corner.y - y };
        assert!(off.abs() < 1e-6, "{endpoint:?}: {corner:?}");
        assert!(corner.distance(on_diagonal(corner.x)) < 1e-6, "{endpoint:?}: {corner:?}");
        let shown: Vec<_> = h.host.borrow().snap_lines.iter().map(|line| line.along).collect();
        assert_eq!(shown, [along], "{endpoint:?}");
    }
    let unlinked = corner_held_at(2, Point::new(337.0, 241.0), Mods { shift: true, ..Mods::NONE }, targets());
    assert!(unlinked.state().quad[2].distance(Point::new(x, y)) < 1e-6);
    assert_eq!(unlinked.host.borrow().snap_lines.len(), 2);
}

/// A line the corner cannot use does not hide one it can: a horizontal edge that ends short of the vertical line's
/// position, and a farther line behind one whose extent the corner would leave.
#[trial]
fn a_linked_corner_tries_every_line_in_reach() {
    let spanned = |along, position, span| {
        let mut target = SnapTarget::new(along, position, SnapKind::LayerEdge);
        target.span = Some(span);
        target
    };
    let (vertical, horizontal) = (craft_behavior::Axis::Y, craft_behavior::Axis::X);
    let at_x = |x: f64| Point::new(x, RECT.y0 + (x - RECT.x0) * RECT.height() / RECT.width());
    let at_y = |y: f64| Point::new(RECT.x0 + (y - RECT.y0) * RECT.width() / RECT.height(), y);
    let free = at_x(336.0);
    for (targets, landing, along) in [
        (vec![SnapTarget::new(vertical, 340.0, SnapKind::Guide), spanned(horizontal, 244.0, (330.0, 338.0))], at_y(244.0), horizontal),
        (vec![spanned(vertical, 338.0, (200.0, 246.0)), spanned(vertical, 341.0, (200.0, 300.0))], at_x(341.0), vertical),
    ] {
        let h = corner_held_at(2, free, Mods::NONE, targets);
        let corner = h.state().quad[2];
        assert!(corner.distance(landing) < 1e-6, "{landing:?}: {corner:?}");
        let shown: Vec<_> = h.host.borrow().snap_lines.iter().map(|line| line.along).collect();
        assert_eq!(shown, [along], "{landing:?}");
    }
}

fn linked_corner_at_edge(end: f64, past_spans: bool, competing: bool) -> Harness {
    let start = BoxState::from_rect(Rect::new(30.0, 30.0, 174.0, 126.0));
    let mut target = SnapTarget::new(craft_behavior::Axis::Y, 222.0, SnapKind::LayerEdge);
    target.span = Some((140.0, end));
    let mut h = harness(start, |config| {
        config.snap = true;
        config.past_spans = past_spans;
        if competing {
            let mut centre = SnapTarget::new(target.along, target.position, SnapKind::LayerCenter);
            centre.span = Some((156.0, 180.0));
            config.targets.push(centre);
        }
        config.targets.push(target);
    });
    let from = h.screen(start.quad[2]);
    let to = h.screen(Point::new(221.0, 150.0));
    frame(&mut h, vec![pointer::moved(from)]);
    frame(&mut h, vec![pointer::press(from)]);
    frame(&mut h, vec![pointer::moved(from + (to - from) * 0.5)]);
    frame(&mut h, vec![pointer::moved(to)]);
    h
}

#[trial]
fn a_linked_corner_respects_the_edge_span_after_scaling() {
    let short = linked_corner_at_edge(155.0, false, false);
    assert!(short.state().quad[2].x < 222.0);
    assert_eq!(short.host.borrow().snapped, 0);
    let long = linked_corner_at_edge(160.0, false, false);
    assert!(long.state().quad[2].distance(Point::new(222.0, 158.0)) < 1e-6);
    assert_eq!(long.host.borrow().snapped, 1);
}

#[trial]
fn a_linked_corner_keeps_the_edge_when_a_centre_also_reaches_the_landing() {
    let h = linked_corner_at_edge(160.0, false, true);
    assert!(h.state().quad[2].distance(Point::new(222.0, 158.0)) < 1e-6);
    assert_eq!(h.host.borrow().snap_lines[0].span, Some((140.0, 160.0)));
}

#[trial]
fn a_linked_corner_extends_the_smart_guide_to_the_snap() {
    let h = linked_corner_at_edge(155.0, true, false);
    let corner = h.state().quad[2];
    assert!(corner.distance(Point::new(222.0, 158.0)) < 1e-6);
    let (lo, hi) = h.host.borrow().snap_lines[0].span.unwrap();
    assert!(lo <= 140.0 && hi >= corner.y);
}

/// Free Transform's corner snaps to a layer edge and a guide alike; an explicit Distort corner snaps to guides only,
/// and a corner the folding rule stops short of a guide crossing claims no line.
#[trial]
fn a_distort_corner_snaps_to_guides_only_and_claims_no_line_it_stops_short_of() {
    let layer_edge = SnapTarget::new(craft_behavior::Axis::X, 230.0, SnapKind::LayerEdge);
    for (mode, expected, lines) in [(TransformMode::Free, Point::new(310.0, 230.0), 2), (TransformMode::Distort, Point::new(310.0, 227.0), 1)] {
        let mut h = harness(BoxState::from_rect(RECT), |config| {
            config.snap = true;
            config.rules = BoxRules::in_mode(mode).with_aspect_linked(false);
            config.targets = vec![layer_edge];
        });
        let from = h.screen(Point::new(300.0, 220.0));
        frame(&mut h, vec![pointer::moved(from)]);
        frame(&mut h, vec![pointer::press(from)]);
        frame(&mut h, vec![pointer::moved(from + by(4.0, 4.0))]);
        frame(&mut h, vec![pointer::moved(from + by(7.0, 7.0))]);
        let corner = h.state().quad[2];
        assert!(corner.distance(expected) < 1e-6, "{mode:?}: {corner:?}, expected {expected:?}");
        assert_eq!(h.host.borrow().snapped, lines, "{mode:?}");
    }

    // The guides cross at (250, 180), past the diagonal from corner 1 to corner 3: corner 0 there would fold the box.
    let mut h = harness(BoxState::from_rect(RECT), |config| {
        config.snap = true;
        config.rules = BoxRules::in_mode(TransformMode::Distort);
        config.targets =
            vec![SnapTarget::new(craft_behavior::Axis::Y, 250.0, SnapKind::Guide), SnapTarget::new(craft_behavior::Axis::X, 180.0, SnapKind::Guide)];
    });
    let from = h.screen(Point::new(100.0, 80.0));
    frame(&mut h, vec![pointer::moved(from)]);
    frame(&mut h, vec![pointer::press(from)]);
    frame(&mut h, vec![pointer::moved(from + by(4.0, 4.0))]);
    frame(&mut h, vec![pointer::moved(from + by(147.0, 97.0))]);
    let q = h.state().quad;
    assert!(q[0].distance(Point::new(250.0, 180.0)) > 1.0, "the crossing would fold the box: {q:?}");
    for i in 0..4 {
        let (a, b, c) = (q[i], q[(i + 1) % 4], q[(i + 2) % 4]);
        assert!((b - a).cross(c - b) > 0.0, "still convex: {q:?}");
    }
    assert_eq!(h.host.borrow().snapped, 0, "a stopped corner reports no guide line");
}

/// Off macOS Control is ⌘: on an explicit Distort corner it keeps the snapping, in Skew and Perspective it suspends it.
#[trial]
fn control_keeps_snapping_on_an_explicit_distort_corner_only() {
    for (mode, snaps) in [(TransformMode::Distort, true), (TransformMode::Skew, false), (TransformMode::Perspective, false)] {
        let mut h = harness(BoxState::from_rect(RECT), |config| {
            config.snap = true;
            config.mods = Some(Mods::CMD);
            config.rules = BoxRules::in_mode(mode);
        });
        h.fixture.os(Platform::Windows);
        let from = h.screen(Point::new(300.0, 220.0));
        frame(&mut h, vec![pointer::moved(from)]);
        frame(&mut h, vec![pointer::press(from)]);
        frame(&mut h, vec![pointer::moved(from + by(4.0, 0.0))]);
        frame(&mut h, vec![pointer::moved(from + by(7.0, 0.0))]);
        let x = h.state().quad[2].x;
        assert_eq!((x - 310.0).abs() < 1e-6, snaps, "{mode:?}: corner at x {x}");
    }
}

/// The rotate handle stands on its stem above the middle of the top side: a drag from it turns the box about its
/// reference point (Shift in rotate steps); the rest of the outside is the tool's, and a click there or on the handle
/// applies nothing. Where the rules refuse rotating there is no handle.
#[trial]
fn the_rotate_handle_turns_the_box_about_its_reference_point_and_the_rest_of_the_outside_is_the_tools() {
    let handle = |config: &mut Config| config.zone = RotateZone::Handle;
    // The points straight above the top side's middle that the handle takes.
    let handle_reach = |h: &mut Harness| -> Vec<Point> {
        (1..80)
            .map(|up| Point::new(200.0, RECT.y0 - f64::from(up)))
            .filter(|&at| {
                hover(h, at);
                h.host.borrow().hovered == Some(BoxPart::Outside)
            })
            .collect()
    };
    let mut h = harness(BoxState::from_rect(RECT), handle);
    let reach = handle_reach(&mut h);
    assert!(!reach.is_empty(), "the handle stands above the top side");
    assert!(reach[0].y < RECT.y0 - 8.0, "on a stem, clear of the top edge's handle: {reach:?}");
    let knob = reach[reach.len() / 2];

    let centre = RECT.center();
    for (mods, angle, within) in [(None, 20.0, 0.01), (Some(Mods::SHIFT), 15.0, 1e-6)] {
        let mut h = harness(BoxState::from_rect(RECT), |config| {
            handle(config);
            config.mods = mods;
        });
        drag(&mut h, knob, Affine::rotate_about(20f64.to_radians(), centre) * knob);
        let state = h.state();
        assert!((state.angle() - angle).abs() < within, "{mods:?}: turned {}, expected {angle}", state.angle());
        assert!(state.pivot.distance(centre) < 1e-9, "about the reference point: {:?}", state.pivot);
        assert_eq!(h.host.borrow().events.last(), Some(&Seen::Commit));
    }

    // Elsewhere outside: nothing of the box.
    let mut h = harness(BoxState::from_rect(RECT), handle);
    let away = Point::new(340.0, 260.0);
    hover(&mut h, away);
    assert_eq!(h.host.borrow().hovered, None, "the rest of the outside is the tool's");
    drag(&mut h, away, Point::new(360.0, 200.0));
    assert!(h.host.borrow().events.is_empty(), "a drag there turns nothing: {:?}", h.host.borrow().events);
    assert_eq!(h.state(), BoxState::from_rect(RECT));
    for at in [away, knob] {
        let at = h.screen(at);
        frame(&mut h, vec![pointer::moved(at)]);
        frame(&mut h, vec![pointer::press(at)]);
        frame(&mut h, vec![pointer::release(at)]);
        frame(&mut h, Vec::new());
    }
    assert_eq!(h.host.borrow().applied, 0, "a click outside or on the handle applies nothing");

    let mut h = harness(BoxState::from_rect(RECT), |config| {
        handle(config);
        config.rules = BoxRules::default().with_allow(BoxAllow::new(false, true, true));
    });
    assert!(handle_reach(&mut h).is_empty(), "no handle where rotating is refused");
}

/// With Alt as the snap suspend key, Alt suspends the snapping and is never the drag's: a corner does not scale about
/// the reference point and an Alt press inside moves the box, not the reference point. Control no longer suspends.
#[trial]
fn with_alt_as_the_snap_key_alt_suspends_snapping_and_no_alt_press_moves_the_reference_point() {
    // (os, the keys held, whether the corner snaps onto 310)
    let cases = [
        (Platform::Mac, None, true),
        (Platform::Mac, Some(Mods::ALT), false),
        (Platform::Mac, Some(Mods::CTRL), true),
        (Platform::Windows, Some(Mods::ALT), false),
    ];
    for (os, held, snaps) in cases {
        let mut h = harness(BoxState::from_rect(RECT), |config| {
            config.snap = true;
            config.suspend = SnapSuspend::Alt;
            config.mods = held;
            config.rules = BoxRules::default().with_aspect_linked(false);
        });
        h.fixture.os(os);
        let from = h.screen(Point::new(300.0, 220.0));
        frame(&mut h, vec![pointer::moved(from)]);
        frame(&mut h, vec![pointer::press(from)]);
        frame(&mut h, vec![pointer::moved(from + by(4.0, 0.0))]);
        frame(&mut h, vec![pointer::moved(from + by(7.0, 0.0))]);
        frame(&mut h, vec![pointer::release(from + by(7.0, 0.0))]);
        let quad = h.state().quad;
        let moved = quad[2].x - RECT.x1;
        let expected = if snaps { 10.0 } else { 7.0 };
        assert!((moved - expected).abs() < 1e-3, "{os:?} {held:?}: moved {moved}, expected {expected}");
        assert!(quad[0].distance(Point::new(RECT.x0, RECT.y0)) < 1e-6, "{os:?} {held:?}: no scaling about the reference point: {quad:?}");
    }

    let mut h = harness(BoxState::from_rect(RECT), |config| {
        config.snap = true;
        config.suspend = SnapSuspend::Alt;
        config.mods = Some(Mods::ALT);
    });
    // 7 right brings the right edge within reach of the guide at 310; the Alt drag stays unsnapped.
    drag(&mut h, Point::new(150.0, 120.0), Point::new(157.0, 120.0));
    let state = h.state();
    assert!(state.quad[0].distance(Point::new(107.0, RECT.y0)) < 1e-3, "the Alt drag moves the box, unsnapped: {:?}", state.quad);
    assert!(state.pivot.distance(Point::new(207.0, 150.0)) < 1e-3, "the reference point rides along: {:?}", state.pivot);
}

/// The resize arrows follow the box's own axes: corner 2's along its bisector, the right edge's along the box's x
/// axis, so a box turned by 30° shows other arrows than a level one.
#[trial]
fn a_turned_box_shows_resize_arrows_along_its_own_axes() {
    use craft_behavior::{Cursor, CursorIcon};
    let cursor_over = |h: &mut Harness, at: Point| {
        hover(h, at);
        craft_ui::runtime::cursor::current(h.fixture.ctx())
    };
    let level = BoxState::from_rect(RECT);
    let turned = level.turned_about_pivot(30f64.to_radians());
    // Level: the corner's arrow at 45°, the edge's at 0°. Turned by 30°: 75° and 30°.
    for (state, corner, edge) in
        [(level, CursorIcon::ResizeNwSe, CursorIcon::ResizeHorizontal), (turned, CursorIcon::ResizeVertical, CursorIcon::ResizeNwSe)]
    {
        let mut h = harness(state, |_| {});
        let at_corner = state.quad[2];
        let at_edge = state.quad[1].midpoint(state.quad[2]);
        assert_eq!(cursor_over(&mut h, at_corner), Some(Cursor::from(corner)), "corner 2 of {:?}", state.quad);
        assert_eq!(cursor_over(&mut h, at_edge), Some(Cursor::from(edge)), "the right edge of {:?}", state.quad);
    }
}

/// Free line ends: a drag of an end reports Begin, Update and Commit for that end only, at any angle, snapped through
/// the canvas's snap unless Control suspends it, and leaves the box value alone; Escape cancels the drag.
#[trial]
fn free_line_ends_move_one_end_and_report_the_drag_for_the_host_to_commit() {
    let (from, to) = (Point::new(RECT.x0, RECT.y1), Point::new(RECT.x1, RECT.y0));
    let line = LineLook::new(from, to).ends(LineEnds::Free);
    let free = |held: Option<Mods>| {
        let mut h = harness(BoxState::from_rect(RECT), |config| {
            config.snap = true;
            config.mods = held;
            config.reference_point = false;
            config.zone = RotateZone::Band;
            config.line = Some(line);
        });
        h.fixture.os(Platform::Mac);
        h
    };
    // 7 right and 30 up, at a slant: the end lands on the guide at 310.
    let dragged_to = to + kurbo_vec(7.0, -30.0);
    for (held, x) in [(None, 310.0), (Some(Mods::CTRL), 307.0)] {
        let mut h = free(held);
        drag(&mut h, to, dragged_to);
        let drags = h.host.borrow().line_ends.clone();
        let phases: Vec<GesturePhase> = drags.iter().map(|drag| drag.phase).collect();
        assert_eq!(phases.first(), Some(&GesturePhase::Begin), "{held:?}: {phases:?}");
        assert_eq!(phases.last(), Some(&GesturePhase::Commit), "{held:?}: {phases:?}");
        assert!(phases[1..phases.len() - 1].iter().all(|phase| *phase == GesturePhase::Update), "{held:?}: {phases:?}");
        assert!(drags.iter().all(|drag| drag.end == LineEnd::To), "only the dragged end moves: {drags:?}");
        let Some(last) = drags.last() else { panic!("no drag reported") };
        assert!(last.at.distance(Point::new(x, dragged_to.y)) < 1e-3, "{held:?}: the end at {:?}, expected x {x}", last.at);
        assert_eq!(h.state(), BoxState::from_rect(RECT), "the box value is unchanged");
        assert!(h.host.borrow().events.is_empty(), "no edit of the box: {:?}", h.host.borrow().events);
    }

    let mut h = free(None);
    let (start, end) = (h.screen(to), h.screen(dragged_to));
    frame(&mut h, vec![pointer::moved(start)]);
    frame(&mut h, vec![pointer::press(start)]);
    frame(&mut h, vec![pointer::moved(start + (end - start) * 0.5)]);
    frame(&mut h, vec![pointer::moved(end)]);
    h.fixture.key(egui::Key::Escape, egui::Modifiers::NONE);
    frame(&mut h, vec![pointer::release(end)]);
    frame(&mut h, Vec::new());
    let phases: Vec<GesturePhase> = h.host.borrow().line_ends.iter().map(|drag| drag.phase).collect();
    assert_eq!(phases.last(), Some(&GesturePhase::Cancel), "Escape cancels the end drag: {phases:?}");
    assert!(!phases.contains(&GesturePhase::Commit), "nothing is committed: {phases:?}");
    assert_eq!(h.host.borrow().discarded, 0, "Escape cancels the drag and does not close the box");
}

/// A line's side handles report their own drag, by side, and neither an end's drag nor an edit of the box.
#[trial]
fn a_lines_side_handle_reports_its_drag_for_the_host_to_commit() {
    let (from, to) = (Point::new(RECT.x0, RECT.y1), Point::new(RECT.x1, RECT.y0));
    let middle = from.midpoint(to);
    let across = kurbo_vec(12.0, 18.0);
    let sides = [middle - across, middle + across];
    for (handle, side) in sides.into_iter().zip([LineSide::Left, LineSide::Right]) {
        let mut h = harness(BoxState::from_rect(RECT), |config| {
            config.reference_point = false;
            config.zone = RotateZone::Band;
            config.line = Some(LineLook::new(from, to).ends(LineEnds::Free).with_sides(Some(sides)));
        });
        let dragged_to = handle + kurbo_vec(5.0, 9.0);
        drag(&mut h, handle, dragged_to);
        let host = h.host.borrow();
        assert!(host.line_sides.iter().all(|drag| drag.side == side), "{side:?}: {:?}", host.line_sides);
        assert_eq!(host.line_sides.first().map(|drag| drag.phase), Some(GesturePhase::Begin));
        let Some(last) = host.line_sides.last() else { panic!("no drag reported") };
        assert!(last.phase == GesturePhase::Commit && last.at.distance(dragged_to) < 1e-3, "{last:?}, expected {dragged_to:?}");
        assert!(host.line_ends.is_empty() && host.events.is_empty(), "only the side is dragged");
    }
}

/// A line-grip drag that began ends with a cancel, never a commit, when the box turns read-only before the release.
#[trial]
fn a_line_drag_cancels_when_the_box_turns_read_only() {
    let (from, to) = (Point::new(RECT.x0, RECT.y1), Point::new(RECT.x1, RECT.y0));
    let middle = from.midpoint(to);
    let across = kurbo_vec(12.0, 18.0);
    let sides = [middle - across, middle + across];
    let mut h = harness(BoxState::from_rect(RECT), |config| {
        config.reference_point = false;
        config.zone = RotateZone::Band;
        config.line = Some(LineLook::new(from, to).ends(LineEnds::Free).with_sides(Some(sides)));
    });
    let (start, end) = (h.screen(sides[0]), h.screen(sides[0] + kurbo_vec(5.0, 9.0)));
    frame(&mut h, vec![pointer::moved(start)]);
    frame(&mut h, vec![pointer::press(start)]);
    frame(&mut h, vec![pointer::moved(start + (end - start) * 0.5)]);
    frame(&mut h, vec![pointer::moved(end)]);
    h.config.borrow_mut().read_only = true;
    frame(&mut h, Vec::new());
    let phases: Vec<GesturePhase> = h.host.borrow().line_sides.iter().map(|drag| drag.phase).collect();
    assert_eq!(phases.last(), Some(&GesturePhase::Cancel), "a read-only box cancels the drag at once: {phases:?}");
    frame(&mut h, vec![pointer::release(end)]);
    frame(&mut h, Vec::new());
    let phases: Vec<GesturePhase> = h.host.borrow().line_sides.iter().map(|drag| drag.phase).collect();
    assert_eq!(phases.first(), Some(&GesturePhase::Begin), "{phases:?}");
    assert_eq!(phases.last(), Some(&GesturePhase::Cancel), "{phases:?}");
    assert!(!phases.contains(&GesturePhase::Commit), "nothing is committed: {phases:?}");
}

/// A line-grip drag that began ends with a cancel, never a commit, when the host takes its control away.
#[trial]
fn a_side_drag_ends_when_the_host_removes_the_side_handles() {
    let (from, to) = (Point::new(RECT.x0, RECT.y1), Point::new(RECT.x1, RECT.y0));
    let middle = from.midpoint(to);
    let across = kurbo_vec(12.0, 18.0);
    let handle = middle - across;
    let look = LineLook::new(from, to).ends(LineEnds::Free);
    let mut h = harness(BoxState::from_rect(RECT), |config| {
        config.reference_point = false;
        config.zone = RotateZone::Band;
        config.line = Some(look.with_sides(Some([handle, middle + across])));
    });
    let (start, end) = (h.screen(handle), h.screen(handle + kurbo_vec(5.0, 9.0)));
    frame(&mut h, vec![pointer::moved(start)]);
    frame(&mut h, vec![pointer::press(start)]);
    frame(&mut h, vec![pointer::moved(start + (end - start) * 0.5)]);
    frame(&mut h, vec![pointer::moved(end)]);
    h.config.borrow_mut().line = Some(look);
    frame(&mut h, Vec::new());
    let phases: Vec<GesturePhase> = h.host.borrow().line_sides.iter().map(|drag| drag.phase).collect();
    assert_eq!(phases.last(), Some(&GesturePhase::Cancel), "the drag ends at once: {phases:?}");
    frame(&mut h, vec![pointer::release(end)]);
    frame(&mut h, Vec::new());
    let phases: Vec<GesturePhase> = h.host.borrow().line_sides.iter().map(|drag| drag.phase).collect();
    assert_eq!(phases.first(), Some(&GesturePhase::Begin), "{phases:?}");
    assert_eq!(phases.last(), Some(&GesturePhase::Cancel), "{phases:?}");
    assert!(!phases.contains(&GesturePhase::Commit), "nothing is committed: {phases:?}");
}

/// The host's value and the box at the press come back on every pass of a line-grip drag, the release included, though
/// the host gives another value meanwhile; after the release nothing is reported.
#[trial]
fn a_line_grip_drag_hands_back_the_hosts_value_and_the_box_from_its_press() {
    let (from, to) = (Point::new(RECT.x0, RECT.y1), Point::new(RECT.x1, RECT.y0));
    let middle = from.midpoint(to);
    let across = kurbo_vec(12.0, 18.0);
    let sides = [middle - across, middle + across];
    let start = BoxState::from_rect(RECT);
    for handle in sides {
        let mut h = harness(start, |config| {
            config.reference_point = false;
            config.zone = RotateZone::Band;
            config.line = Some(LineLook::new(from, to).ends(LineEnds::Free).with_sides(Some(sides)));
        });
        let (press, end) = (h.screen(handle), h.screen(handle + kurbo_vec(5.0, 9.0)));
        frame(&mut h, vec![pointer::moved(press)]);
        frame(&mut h, vec![pointer::press(press)]);
        h.config.borrow_mut().snapshot = 2;
        frame(&mut h, vec![pointer::moved(press + (end - press) * 0.5)]);
        frame(&mut h, vec![pointer::moved(end)]);
        frame(&mut h, vec![pointer::release(end)]);
        let during = h.host.borrow().snapshots.len();
        frame(&mut h, Vec::new());
        let host = h.host.borrow();
        assert_eq!(host.snapshots.len(), during, "nothing is reported once the press has ended");
        assert!(host.snapshots.len() >= 4, "the press, both moves and the release report it: {:?}", host.snapshots);
        assert!(
            host.snapshots.iter().all(|(value, state)| *value == 1 && *state == Some(start)),
            "the press's own value and box: {:?}",
            host.snapshots
        );
    }
}

/// The reference point snaps to the turned box's nine points and to nothing else, with the canvas's snapping on or
/// off: 2 units off the guide at 160 it stays put.
#[trial]
fn the_reference_point_snaps_to_the_turned_boxs_points_only() {
    let turned = BoxState::from_rect(RECT).turned_about_pivot(30f64.to_radians());
    for snap in [true, false] {
        let mut h = harness(turned, |config| config.snap = snap);
        let centre = turned.pivot;
        drag(&mut h, centre, Point::new(158.0, 150.0));
        let pivot = h.state().pivot;
        assert!(pivot.distance(Point::new(158.0, 150.0)) < 1e-6, "snap {snap}: no pull to the guide: {pivot:?}");
        let corner = turned.quad[1];
        drag(&mut h, pivot, corner + kurbo_vec(-2.0, 1.0));
        let pivot = h.state().pivot;
        assert!(pivot.distance(corner) < 1e-6, "snap {snap}: onto the corner: {pivot:?} vs {corner:?}");
        assert_eq!(h.state().quad, turned.quad, "the box never moved");
    }
}

/// A press beside the reference point's middle keeps that offset through the drag: the point, not the pointer, snaps
/// onto a place of the box, and away from the places it moves as far as the pointer does.
#[trial]
fn a_reference_point_pressed_beside_its_middle_lands_on_the_place_it_snaps_to() {
    use craft_behavior::Anchor9;
    let start = BoxState::from_rect(RECT);
    let corner = start.point_at(Anchor9::TopRight);
    let off = kurbo_vec(3.0, 3.0);
    let mut h = upright();
    drag(&mut h, start.pivot + off, corner + off + kurbo_vec(-2.0, 1.0));
    assert_eq!(h.state().anchor_of_pivot(), Some(Anchor9::TopRight), "{:?}", h.state().pivot);

    let mut h = upright();
    let travel = kurbo_vec(40.0, 20.0);
    drag(&mut h, start.pivot + off, start.pivot + off + travel);
    assert_eq!(h.state().quad, start.quad, "the press took the reference point, so the box stays");
    let pivot = h.state().pivot;
    assert!(pivot.distance(start.pivot + travel) < 1e-6, "the point keeps its offset from the pointer: {pivot:?}");
}

/// The reference point's pointer: the black arrow with the target mark beside it.
fn reference_pointer() -> Cursor {
    PaintedCursor::badged_arrow(CursorBadge::Target).into()
}

/// The cursor the last pass settled on.
fn cursor_of(h: &Harness) -> Option<Cursor> {
    craft_ui::runtime::cursor::current(h.fixture.ctx())
}

/// Hovers `at` and returns the hovered part and the cursor there.
fn hovered_cursor(h: &mut Harness, at: Point) -> (Option<BoxPart>, Option<Cursor>) {
    hover(h, at);
    (h.host.borrow().hovered, cursor_of(h))
}

/// A Free Transform box: the reference point's pointer on, `setup` for the rest.
fn free_transform(setup: impl FnOnce(&mut Config)) -> Harness {
    harness(BoxState::from_rect(RECT), |config| {
        config.reference_pointer = true;
        setup(config);
    })
}

/// Free Transform before a drag, with Alt held inside the box and outside it (near a corner, where it turns, and far
/// out), and over the shown reference point with or without Alt: the pointer is the reference point's, as a press
/// there places the point. Alt over a corner or an edge keeps that handle's scale pointer, and without Alt the box
/// keeps its pointers.
#[trial]
fn alt_and_the_shown_reference_point_show_the_reference_point_pointer_and_the_handles_keep_theirs() {
    let inside = Point::new(150.0, 120.0);
    let near = Point::new(RECT.x1 + 10.0, RECT.y1 + 10.0);
    let far = Point::new(RECT.x1 + 60.0, RECT.y1 + 60.0);
    let pivot = RECT.center();
    let corner = Point::new(RECT.x1, RECT.y1);
    let edge = Point::new(RECT.x1, 110.0);
    let mut plain = free_transform(|_| {});
    let mut alt = free_transform(|config| config.mods = Some(Mods::ALT));

    for (at, part, what) in
        [(inside, BoxPart::Inside, "inside"), (near, BoxPart::Outside, "outside near a corner"), (far, BoxPart::Outside, "far outside")]
    {
        assert_eq!(hovered_cursor(&mut alt, at), (Some(part), Some(reference_pointer())), "Alt {what}");
    }
    assert_eq!(hovered_cursor(&mut plain, inside), (Some(BoxPart::Inside), Some(Cursor::System(CursorIcon::Move))), "inside without Alt");
    let (part, turn) = hovered_cursor(&mut plain, near);
    assert!(
        part == Some(BoxPart::Outside) && matches!(turn, Some(Cursor::Painted(PaintedCursor::Turn { .. }))),
        "near a corner without Alt: {turn:?}"
    );
    assert_eq!(hovered_cursor(&mut plain, far), (Some(BoxPart::Outside), Some(Cursor::System(CursorIcon::Alias))), "far outside without Alt");

    for (h, held) in [(&mut plain, "without Alt"), (&mut alt, "with Alt")] {
        assert_eq!(hovered_cursor(h, pivot), (Some(BoxPart::Pivot), Some(reference_pointer())), "the shown reference point {held}");
    }

    for (at, part, what) in [(corner, BoxPart::Corner(2), "a corner"), (edge, BoxPart::Edge(1), "an edge")] {
        let (plain_part, plain_cursor) = hovered_cursor(&mut plain, at);
        let (alt_part, alt_cursor) = hovered_cursor(&mut alt, at);
        assert_eq!((plain_part, alt_part), (Some(part), Some(part)), "{what}");
        assert!(matches!(plain_cursor, Some(Cursor::System(_))), "{what}: a scale pointer: {plain_cursor:?}");
        assert_eq!(alt_cursor, plain_cursor, "Alt over {what} keeps the scale pointer");
    }

    // A hidden reference point: an Alt press in the middle places it (pinned above), so the pointer says so.
    let mut hidden = free_transform(|config| {
        config.reference_point = false;
        config.mods = Some(Mods::ALT);
    });
    assert_eq!(hovered_cursor(&mut hidden, pivot), (Some(BoxPart::Inside), Some(reference_pointer())), "Alt over a hidden point's middle");
}

/// A border zone takes a press outside only within its reach of the sides: with Alt the pointer is the reference
/// point's there, and past the reach, where the press does nothing, it stays the plain arrow.
#[trial]
fn alt_past_a_border_zones_reach_keeps_the_plain_arrow() {
    let mut h = free_transform(|config| {
        config.zone = RotateZone::border(28.0);
        config.mods = Some(Mods::ALT);
    });
    let side = Point::new(RECT.x1, RECT.center().y);
    assert_eq!(hovered_cursor(&mut h, side + kurbo_vec(14.0, 0.0)), (Some(BoxPart::Outside), Some(reference_pointer())), "within the reach");
    assert_eq!(
        hovered_cursor(&mut h, side + kurbo_vec(60.0, 0.0)),
        (Some(BoxPart::Outside), Some(Cursor::System(CursorIcon::Default))),
        "past the reach"
    );
}

/// During a drag the pointer stays the one the drag had before: an Alt press inside drags the reference point with
/// the crosshair, as does a plain drag of the shown point, and Alt pressed during a move keeps the move pointer.
#[trial]
fn a_drag_keeps_its_pointer_with_or_without_alt() {
    let held = |h: &mut Harness, from: Point, mid_drag: Option<Mods>| {
        let start = h.screen(from);
        frame(h, vec![pointer::moved(start)]);
        frame(h, vec![pointer::press(start)]);
        frame(h, vec![pointer::moved(start + by(10.0, 6.0))]);
        if let Some(mods) = mid_drag {
            h.config.borrow_mut().mods = Some(mods);
        }
        frame(h, vec![pointer::moved(start + by(20.0, 12.0))]);
        let cursor = cursor_of(h);
        frame(h, vec![pointer::release(start + by(20.0, 12.0))]);
        frame(h, Vec::new());
        cursor
    };
    let mut alt = free_transform(|config| config.mods = Some(Mods::ALT));
    assert_eq!(held(&mut alt, Point::new(150.0, 120.0), None), Some(Cursor::System(CursorIcon::Crosshair)), "an Alt drag from inside");
    let mut plain = free_transform(|_| {});
    assert_eq!(held(&mut plain, RECT.center(), None), Some(Cursor::System(CursorIcon::Crosshair)), "a drag of the shown point");
    let mut moving = free_transform(|_| {});
    assert_eq!(held(&mut moving, Point::new(150.0, 120.0), Some(Mods::ALT)), Some(Cursor::System(CursorIcon::Move)), "Alt during a move");
}

/// A `TransformOverlay` over `session` on a canvas, with the modifiers the frames hold (no `mods`, as PhotoCraft
/// shows Free Transform), and the view it shows.
fn overlay(session: TransformSession<()>, reach: TransformReach, reference_pointer: bool) -> (Fixture, Rc<RefCell<CanvasView>>) {
    let settings = TransformSettings::default();
    let view = Rc::new(RefCell::new(CanvasView::new(egui::Rect::NOTHING, Point::ZERO, 1.0)));
    let shown_view = Rc::clone(&view);
    let mut fixture = Fixture::new(move |ui| {
        let room = ui.available_rect_before_wrap();
        let at = CanvasView::new(room, Point::new(f64::from(room.width()) / 2.0, f64::from(room.height()) / 2.0), 1.0);
        *shown_view.borrow_mut() = at;
        Canvas::new("Document").view(at).show(ui, |ui, body| {
            TransformOverlay::new("Transform", &session, &settings).reach(reach).reference_point_pointer(reference_pointer).show_at(ui, body.rect)
        });
    });
    fixture.settle();
    (fixture, view)
}

/// The first update of a turn already shows the angle the fields take from the turned corners: the slope of a slid edge,
/// a V skew until then, is part of it (storytold/photocraft#28330).
#[trial]
fn the_overlays_first_turn_reading_counts_the_slope_of_a_slid_edge() {
    let shown = |state: BoxState| {
        let (mut fixture, view) = overlay(TransformSession::with_state(RECT, state), TransformReach::Box, false);
        let at = view.borrow().to_screen(Point::new(RECT.x0 - 10.0, RECT.y0 - 10.0));
        fixture.frame(vec![pointer::moved(at)]);
        fixture.frame(vec![pointer::press(at)]);
        fixture.frame(vec![pointer::moved(at + by(40.0, 0.0))]);
        fixture.frame(Vec::new());
        let texts: Vec<String> = fixture.texts().iter().map(|run| run.text.clone()).collect();
        let label = texts.iter().position(|text| text == "Angle:").unwrap_or_else(|| panic!("no angle row: {texts:?}"));
        let number: String = texts[label + 1].replace(',', ".").chars().filter(|c| c.is_ascii_digit() || matches!(c, '.' | '-')).collect();
        number.parse::<f64>().expect("a number")
    };
    let plain = BoxState::from_rect(RECT);
    let mut quad = plain.quad;
    quad[1].y += 40.0;
    quad[2].y += 40.0;
    let slope = (40.0 / RECT.width()).atan().to_degrees();
    let (turned, slid) = (shown(plain), shown(BoxState::new(quad, plain.pivot)));
    assert!(turned > 1.0, "the drag turns the box: {turned}");
    assert!((slid - turned - slope).abs() < 0.11, "the bubble shows {slid}, not {turned} and the slope {slope}");
}

/// The cursor after hovering the document point `at` with `held` down in the frames.
fn overlay_cursor(fixture: &mut Fixture, view: &RefCell<CanvasView>, at: Point, held: egui::Modifiers) -> Option<Cursor> {
    let to = view.borrow().to_screen(at);
    fixture.hold(held);
    fixture.frame(vec![pointer::moved(to)]);
    fixture.frame(Vec::new());
    craft_ui::runtime::cursor::current(fixture.ctx())
}

/// The Free Transform overlay reads Alt from the frame's own modifiers (the host passes no `mods`): held, the pointer
/// inside and outside is the reference point's; let go, the move pointer and the turn arrow come back.
#[trial]
fn the_overlay_takes_alt_from_the_held_modifiers() {
    let (mut fixture, view) = overlay(TransformSession::new(RECT), TransformReach::Box, true);
    let (inside, near) = (Point::new(150.0, 120.0), Point::new(RECT.x1 + 10.0, RECT.y1 + 10.0));
    assert_eq!(overlay_cursor(&mut fixture, &view, inside, egui::Modifiers::ALT), Some(reference_pointer()), "Alt inside");
    assert_eq!(overlay_cursor(&mut fixture, &view, near, egui::Modifiers::ALT), Some(reference_pointer()), "Alt outside");
    assert_eq!(overlay_cursor(&mut fixture, &view, inside, egui::Modifiers::NONE), Some(Cursor::System(CursorIcon::Move)), "inside");
    let turn = overlay_cursor(&mut fixture, &view, near, egui::Modifiers::NONE);
    assert!(matches!(turn, Some(Cursor::Painted(PaintedCursor::Turn { .. }))), "outside: {turn:?}");
}

/// A box that offers only its move reach moves with Alt too, so its pointer stays the move pointer.
#[trial]
fn a_move_only_reach_keeps_the_move_pointer_with_alt() {
    let (mut fixture, view) = overlay(TransformSession::new(RECT), TransformReach::MoveOnly { points: 38.0 }, true);
    let at = Point::new(RECT.x1 + 24.0, 150.0);
    assert_eq!(overlay_cursor(&mut fixture, &view, at, egui::Modifiers::ALT), Some(Cursor::System(CursorIcon::Move)));
}

/// The Free Transform overlay with the inside arrow on: at rest the pointer inside is the black arrow. Held Ctrl or
/// Alt, a drag that moves the box, the handles and the outside keep the pointers they have with it off.
#[trial]
fn the_inside_arrow_shows_only_inside_at_rest_without_a_modifier() {
    let shown = |on: bool| {
        let (session, settings) = (TransformSession::<()>::new(RECT), TransformSettings::default());
        let view = Rc::new(RefCell::new(CanvasView::new(egui::Rect::NOTHING, Point::ZERO, 1.0)));
        let shown_view = Rc::clone(&view);
        let mut fixture = Fixture::new(move |ui| {
            let room = ui.available_rect_before_wrap();
            let at = CanvasView::new(room, Point::new(f64::from(room.width()) / 2.0, f64::from(room.height()) / 2.0), 1.0);
            *shown_view.borrow_mut() = at;
            Canvas::new("Document")
                .view(at)
                .show(ui, |ui, body| TransformOverlay::new("Transform", &session, &settings).inside_arrow_pointer(on).show_at(ui, body.rect));
        });
        fixture.settle();
        (fixture, view)
    };
    let (mut on, on_view) = shown(true);
    let (mut off, off_view) = shown(false);
    let (none, arrow) = (egui::Modifiers::NONE, Some(Cursor::Painted(PaintedCursor::BlackArrow)));
    assert_eq!(overlay_cursor(&mut on, &on_view, INSIDE, none), arrow, "at rest inside");
    assert_eq!(overlay_cursor(&mut off, &off_view, INSIDE, none), Some(Cursor::System(CursorIcon::Move)), "off");

    let (corner, edge) = (Point::new(RECT.x1, RECT.y1), Point::new(RECT.x1, 110.0));
    for (at, held, what) in [
        (INSIDE, egui::Modifiers::COMMAND, "Ctrl inside"),
        (INSIDE, egui::Modifiers::ALT, "Alt inside"),
        (corner, none, "a corner"),
        (edge, none, "an edge"),
        (NEAR, none, "outside near a corner"),
        (corner, egui::Modifiers::COMMAND, "Ctrl over a corner"),
    ] {
        let with = overlay_cursor(&mut on, &on_view, at, held);
        assert_ne!(with, arrow, "{what}");
        assert_eq!(with, overlay_cursor(&mut off, &off_view, at, held), "{what}");
    }

    overlay_cursor(&mut on, &on_view, INSIDE, none);
    let start = on_view.borrow().to_screen(INSIDE);
    on.frame(vec![pointer::press(start)]);
    on.frame(vec![pointer::moved(start + by(10.0, 6.0))]);
    on.frame(vec![pointer::moved(start + by(20.0, 12.0))]);
    assert_eq!(craft_ui::runtime::cursor::current(on.ctx()), Some(Cursor::System(CursorIcon::Move)), "during a move");
}

/// Alt is a held key also where it is the canvas's snap key and no drag reads it, so it keeps the move pointer; and
/// the strips outside the frame that a move-only reach takes are not the inside.
#[trial]
fn the_inside_arrow_yields_to_an_alt_snap_key_and_to_a_move_only_reach() {
    let arrow = Some(Cursor::Painted(PaintedCursor::BlackArrow));
    let moves = (Some(BoxPart::Inside), Some(Cursor::System(CursorIcon::Move)));
    let mut h = harness(BoxState::from_rect(RECT), |config| {
        config.inside_arrow = true;
        config.snap = true;
        config.suspend = SnapSuspend::Alt;
    });
    assert_eq!(hovered_cursor(&mut h, INSIDE), (Some(BoxPart::Inside), arrow), "no key held");
    h.config.borrow_mut().mods = Some(Mods::ALT);
    assert_eq!(hovered_cursor(&mut h, INSIDE), moves, "Alt, the snap key");
    let mut strips = harness(BoxState::from_rect(RECT), |config| {
        config.inside_arrow = true;
        config.reach = TransformReach::MoveOnly { points: 38.0 };
    });
    assert_eq!(hovered_cursor(&mut strips, Point::new(RECT.x1 + 24.0, 150.0)), moves, "a move-only strip");
}

/// The centre's hit circle reaches past the outline of a short box with a hidden reference point: a press there
/// moves the box, but the pointer is not inside the box, so it stays the move pointer.
#[trial]
fn the_inside_arrow_stays_within_the_outline_of_a_short_box() {
    let short = Rect::new(100.0, 80.0, 300.0, 84.0);
    let mut h = harness(BoxState::from_rect(short), |config| {
        config.inside_arrow = true;
        config.reference_point = false;
    });
    let arrow = Some(Cursor::Painted(PaintedCursor::BlackArrow));
    assert_eq!(hovered_cursor(&mut h, Point::new(230.0, 82.0)), (Some(BoxPart::Inside), arrow), "within the outline");
    let moves = (Some(BoxPart::Inside), Some(Cursor::System(CursorIcon::Move)));
    assert_eq!(hovered_cursor(&mut h, Point::new(190.0, 78.0)), moves, "above the outline, within the centre's circle");
    assert_eq!(hovered_cursor(&mut h, Point::new(190.0, 88.0)), moves, "below the outline, within the centre's circle");
}

// Without the reference point's pointer (every box but Free Transform's), Alt keeps today's pointers, though an Alt
// press inside or outside still places the reference point.

/// Inside, near a corner and far out from `RECT`, in document units.
const INSIDE: Point = Point::new(150.0, 120.0);
const NEAR: Point = Point::new(RECT.x1 + 10.0, RECT.y1 + 10.0);
const FAR: Point = Point::new(RECT.x1 + 60.0, RECT.y1 + 60.0);

fn turns(cursor: &Option<Cursor>) -> bool {
    matches!(cursor, Some(Cursor::Painted(PaintedCursor::Turn { .. })))
}

/// A scale-only session overlay (rotate, skew and distort refused, as Content-Aware Scale has it), Alt held in the
/// frames: `Move` inside, and outside the box sets no pointer at all: a box that refuses rotation declares no
/// outside part, the same rule `a_sides_only_box_takes_presses_on_its_side_edges_only` pins for presses. What this
/// trial pins is that the reference point's pointer shows on neither half.
#[trial]
fn alt_keeps_todays_pointers_on_a_scale_only_overlay() {
    let scale_only = TransformSession::new(RECT).allow(BoxAllow::new(false, false, false).with_warp(false));
    let (mut fixture, view) = overlay(scale_only, TransformReach::Box, false);
    let alt = egui::Modifiers::ALT;
    assert_eq!(overlay_cursor(&mut fixture, &view, INSIDE, alt), Some(Cursor::System(CursorIcon::Move)), "Alt inside");
    assert_eq!(overlay_cursor(&mut fixture, &view, NEAR, alt), None, "Alt outside");
}

/// A box without the reference point and the inside move (the Frame tool's), Alt held: the turn arrow near a corner,
/// `Alias` further out.
#[trial]
fn alt_keeps_todays_pointers_on_a_box_without_reference_point_or_inside_move() {
    let mut h = harness(BoxState::from_rect(RECT), |config| {
        config.reference_point = false;
        config.inside_moves = false;
        config.mods = Some(Mods::ALT);
    });
    let (part, cursor) = hovered_cursor(&mut h, NEAR);
    assert!(part == Some(BoxPart::Outside) && turns(&cursor), "Alt near a corner: {cursor:?}");
    assert_eq!(hovered_cursor(&mut h, FAR), (Some(BoxPart::Outside), Some(Cursor::System(CursorIcon::Alias))), "Alt far out");
}

/// The rotate band without the reference point and the inside move (the Move tool's transform controls), Alt held:
/// the turn arrow in the band at every corner.
#[trial]
fn alt_keeps_the_turn_arrow_in_the_rotate_band() {
    let mut h = harness(BoxState::from_rect(RECT), |config| {
        config.zone = RotateZone::Band;
        config.reference_point = false;
        config.inside_moves = false;
        config.mods = Some(Mods::ALT);
    });
    for (corner, at) in BoxState::from_rect(RECT).quad.iter().enumerate() {
        let out = (*at - RECT.center()).normalize() * 14.0;
        let (part, cursor) = hovered_cursor(&mut h, *at + out);
        assert!(part == Some(BoxPart::Outside) && turns(&cursor), "Alt at corner {corner}: {cursor:?}");
    }
}

/// The default box without the opt-in, Alt held: `Move` inside and the crosshair over the shown reference point.
#[trial]
fn alt_keeps_todays_pointers_on_the_default_box() {
    let mut h = harness(BoxState::from_rect(RECT), |config| config.mods = Some(Mods::ALT));
    assert_eq!(hovered_cursor(&mut h, INSIDE), (Some(BoxPart::Inside), Some(Cursor::System(CursorIcon::Move))), "Alt inside");
    assert_eq!(
        hovered_cursor(&mut h, RECT.center()),
        (Some(BoxPart::Pivot), Some(Cursor::System(CursorIcon::Crosshair))),
        "the shown reference point"
    );
}

#[trial]
fn a_shown_box_takes_no_press_and_no_key_and_leaves_both_to_the_tool() {
    let reported = Rc::new(Cell::new(0usize));
    let sink = Rc::clone(&reported);
    // The view shows the room's centre as the document point of the same numbers, so document and screen points
    // coincide.
    let view = |room: egui::Rect| CanvasView::new(room, Point::new(f64::from(room.center().x), f64::from(room.center().y)), 1.0);
    let mut fixture = ToolFixture::with_view("Document", Presses::default(), view, move |ui, body| {
        let shown = TransformBox::new("Free Transform", Bind::given(BoxState::from_rect(RECT)), RECT, 0.0)
            .reach(TransformReach::Shown)
            .show_at(ui, body.rect);
        sink.set(sink.get() + usize::from(shown.apply.is_some()) + usize::from(shown.discard) + shown.edit.events.len());
    });
    // A handle, the inside and the outside of the box.
    for at in [Pos2::new(300.0, 220.0), Pos2::new(200.0, 150.0), Pos2::new(350.0, 270.0)] {
        fixture.press_at(at).release_at(at);
    }
    assert_eq!(fixture.tool().count, 3, "every press reaches the tool");
    for key in [Key::ArrowRight, Key::Enter, Key::Escape] {
        fixture.fixture().key(key, Modifiers::NONE);
    }
    assert_eq!(reported.get(), 0, "the box reported no edit, apply or discard");
    assert!(fixture.fixture().by_label("Bottom right corner").is_none(), "a shown box has no part in the accessibility tree");
    let framed = |shape: &Shape| matches!(shape, Shape::Path(path) if path.closed && path.points.len() == 4);
    assert!(fixture.fixture().frame_shapes().iter().any(framed), "the box still paints its frame");
}

/// The host of a distort pad in a dialog: the box it keeps, what the box reported and how the dialog closed.
struct Pad {
    host: Host,
    closed: Option<CloseReason>,
}

/// A Free Distort pad as the effects dialogs show it, with `session_commit` off, in an open dialog whose Enter is OK
/// and whose Escape cancels. The pad's view is kept in the host.
fn pad() -> (Fixture, Rc<RefCell<Pad>>) {
    let state = BoxState::from_rect(RECT);
    let host = Host {
        state,
        shown: None,
        before: None,
        events: Vec::new(),
        applied: 0,
        discarded: 0,
        picked: None,
        hovered: None,
        clicks: Vec::new(),
        id: egui::Id::NULL,
        view: CanvasView::new(egui::Rect::NOTHING, Point::ZERO, 1.0),
        guide_events: 0,
        snapped: 0,
        snap_lines: Vec::new(),
        line_ends: Vec::new(),
        line_sides: Vec::new(),
        turns: Vec::new(),
        snapshots: Vec::new(),
    };
    let pad = Rc::new(RefCell::new(Pad { host, closed: None }));
    let shown = Rc::clone(&pad);
    let mut fixture = Fixture::new(move |ui| {
        let mut open = true;
        let dialog = Dialog::new("Free Distort")
            .opened(Bind::bound(&mut open))
            .close_on_enter(true)
            .buttons([FooterButton::new("OK", DialogRole::Accept), FooterButton::new("Cancel", DialogRole::Cancel)])
            .show(ui, |ui, _| {
                let (room, _) = ui.allocate_exact_size(egui::vec2(400.0, 300.0), egui::Sense::hover());
                let view = CanvasView::new(room, Point::new(f64::from(room.width()) / 2.0, f64::from(room.height()) / 2.0), 1.0);
                let state = {
                    let mut pad = shown.borrow_mut();
                    pad.host.view = view;
                    pad.host.state
                };
                let canvas = Canvas::new("Document").view(view).show_at(ui, room, |ui, body| {
                    TransformBox::new("Free Transform", Bind::given(state), RECT, 0.0)
                        .rules(BoxRules::in_mode(TransformMode::Distort))
                        .reference_point(false)
                        .inside_moves(false)
                        .session_commit(false)
                        .show_at(ui, body.rect)
                });
                if let Some(output) = canvas.inner {
                    absorb(&mut shown.borrow_mut().host, &output, false);
                }
            });
        if dialog.output.closed.is_some() {
            shown.borrow_mut().closed = dialog.output.closed;
        }
    });
    fixture.settle();
    (fixture, pad)
}

#[trial]
fn a_box_without_session_commit_leaves_enter_and_escape_to_the_dialog() {
    for (key, closed) in [(Key::Enter, CloseReason::Activated), (Key::Escape, CloseReason::Escape)] {
        let (mut fixture, pad) = pad();
        // A click on a handle gives the box the keyboard, where the session's Enter and Escape would be its own.
        let corner = pad.borrow().host.view.to_screen(Point::new(300.0, 220.0));
        fixture.frame(vec![pointer::moved(corner)]);
        fixture.frame(vec![pointer::press(corner)]);
        fixture.frame(vec![pointer::release(corner)]);
        fixture.key(Key::ArrowRight, Modifiers::NONE);
        let moved = pad.borrow().host.state.quad[0].x - RECT.x0;
        assert!((moved - 1.0).abs() < 1e-6, "an arrow still moves the box by one unit: {moved}");
        fixture.key(key, Modifiers::NONE);
        fixture.settle();
        let pad = pad.borrow();
        assert_eq!((pad.host.applied, pad.host.discarded), (0, 0), "{key:?}: the box takes neither Enter nor Escape");
        assert_eq!(pad.closed, Some(closed), "{key:?}: the dialog around the canvas gets it");
    }
}

#[trial]
fn a_drags_escape_still_cancels_it_in_a_box_without_session_commit() {
    let (mut fixture, pad) = pad();
    let start = pad.borrow().host.view.to_screen(Point::new(300.0, 220.0));
    fixture.frame(vec![pointer::moved(start)]);
    fixture.frame(vec![pointer::press(start)]);
    fixture.frame(vec![pointer::moved(start + by(8.0, 6.0))]);
    fixture.frame(vec![pointer::moved(start + by(16.0, 12.0))]);
    assert!(pad.borrow().host.state != BoxState::from_rect(RECT), "the drag moved the corner");
    fixture.key(Key::Escape, Modifiers::NONE);
    fixture.frame(vec![pointer::release(start + by(16.0, 12.0))]);
    fixture.settle();
    let pad = pad.borrow();
    assert_eq!(pad.host.state, BoxState::from_rect(RECT), "Escape put the box back");
    assert!(pad.host.events.contains(&Seen::Cancel), "the drag was cancelled: {:?}", pad.host.events);
}

/// A box whose handle set shows only some handles takes no press, key or drag on the others: a sides-only box (a
/// paragraph frame's width) takes its right and left edges only, a corners-only box no edge.
#[trial]
fn a_sides_only_box_takes_presses_on_its_side_edges_only() {
    // Rotation refused: no outside parts and no knob, so a press off the shown handles reaches nothing of the box.
    let no_turn = || free_rules().with_allow(BoxAllow::new(false, true, true));
    let sides = |config: &mut Config| {
        config.rules = no_turn().with_handles(BoxHandles::Sides);
        config.inside_moves = false;
        config.reference_point = false;
    };
    // Just off the bottom right corner: within the corner's reach, outside both side bands that meet there.
    let off_corner = Point::new(305.0, 225.0);
    let mut all = harness(BoxState::from_rect(RECT), |config| {
        sides(config);
        config.rules = no_turn();
    });
    hover(&mut all, off_corner);
    assert_eq!(all.host.borrow().hovered, Some(BoxPart::Corner(2)), "with every handle the corner takes the point");

    let mut h = harness(BoxState::from_rect(RECT), sides);
    hover(&mut h, off_corner);
    assert_eq!(h.host.borrow().hovered, None, "a hidden corner takes no press");
    drag(&mut h, off_corner, Point::new(325.0, 245.0));
    assert_eq!(h.state(), BoxState::from_rect(RECT), "a drag from a hidden corner moves nothing");
    assert!(h.host.borrow().events.is_empty(), "and starts no gesture: {:?}", h.host.borrow().events);
    for hidden in [Point::new(200.0, 80.0), Point::new(200.0, 220.0)] {
        hover(&mut h, hidden);
        assert_eq!(h.host.borrow().hovered, None, "the hidden edge at {hidden:?} takes no press");
    }

    drag(&mut h, Point::new(300.0, 110.0), Point::new(320.0, 110.0));
    let quad = h.state().quad;
    assert!((quad[1].x - 320.0).abs() < 1e-6 && (quad[2].x - 320.0).abs() < 1e-6, "the right side moved: {quad:?}");
    drag(&mut h, Point::new(100.0, 110.0), Point::new(80.0, 110.0));
    let quad = h.state().quad;
    assert!((quad[0].x - 80.0).abs() < 1e-6 && (quad[3].x - 80.0).abs() < 1e-6, "the left side moved: {quad:?}");

    let mut picks = Vec::new();
    h.fixture.key(egui::Key::Tab, egui::Modifiers::NONE).settle();
    picks.extend(h.host.borrow().picked);
    for _ in 0..3 {
        h.fixture.key(egui::Key::PageDown, egui::Modifiers::NONE).settle();
        picks.extend(h.host.borrow().picked);
    }
    assert!(picks.iter().all(|part| matches!(part, BoxPart::Edge(1) | BoxPart::Edge(3))), "the keys reach the shown sides only: {picks:?}");
    assert!(picks.contains(&BoxPart::Edge(1)) && picks.contains(&BoxPart::Edge(3)), "and both of them: {picks:?}");

    let mut corners = harness(BoxState::from_rect(RECT), |config| {
        sides(config);
        config.rules = no_turn().with_handles(BoxHandles::Corners);
    });
    for hidden in [Point::new(200.0, 80.0), Point::new(200.0, 220.0), Point::new(300.0, 150.0)] {
        hover(&mut corners, hidden);
        assert_eq!(corners.host.borrow().hovered, None, "a corners-only box's edge at {hidden:?} takes no press");
    }
    hover(&mut corners, off_corner);
    assert_eq!(corners.host.borrow().hovered, Some(BoxPart::Corner(2)), "its corners still do");
}

/// The rotate knob stands above the box, or below it at the canvas's top edge; a ⇧ drag on it turns the box by whole
/// rotate steps under the grab pointer, and a click on it applies nothing. The knob is found as the app finds it, by
/// its access-tree name.
#[trial]
fn a_knob_sits_below_a_box_at_the_top_turns_in_shift_steps_and_a_click_on_it_applies_nothing() {
    let knob_of = |h: &Harness| h.fixture.by_label("Rotate").map(|target| target.center());
    let knob_zone = |config: &mut Config| {
        config.zone = RotateZone::Knob;
        config.reference_point = false;
    };

    // The harness's view puts the document's origin at the canvas's top left: a box at y 0 has no room above.
    let at_top = Rect::new(100.0, 0.0, 300.0, 140.0);
    let h = harness(BoxState::from_rect(at_top), knob_zone);
    let knob = knob_of(&h).expect("the knob has a node named by the box's words");
    let bottom = h.screen(Point::new(200.0, 140.0));
    assert!((knob.x - bottom.x).abs() < 0.5 && knob.y > bottom.y, "at the top edge the knob stands below: {knob:?} vs {bottom:?}");

    let mut h = harness(BoxState::from_rect(RECT), knob_zone);
    let knob = knob_of(&h).expect("the knob has a node");
    let top = h.screen(Point::new(200.0, 80.0));
    assert!((knob.x - top.x).abs() < 0.5 && knob.y < top.y, "with room above the knob stands above: {knob:?} vs {top:?}");

    frame(&mut h, vec![pointer::moved(knob)]);
    frame(&mut h, vec![pointer::press(knob)]);
    frame(&mut h, vec![pointer::release(knob)]);
    frame(&mut h, Vec::new());
    assert_eq!(h.host.borrow().applied, 0, "a click on the knob is not a click outside");
    assert_eq!(h.state(), BoxState::from_rect(RECT), "and turns nothing");

    h.config.borrow_mut().mods = Some(Mods::SHIFT);
    let centre = h.screen(RECT.center());
    let around = |degrees: f32| {
        let (sin, cos) = degrees.to_radians().sin_cos();
        let v = knob - centre;
        centre + by(v.x * cos - v.y * sin, v.x * sin + v.y * cos)
    };
    frame(&mut h, vec![pointer::moved(knob)]);
    assert_eq!(h.fixture.cursor_icon(), egui::CursorIcon::Grab, "the knob offers to be taken hold of");
    frame(&mut h, vec![pointer::press(knob)]);
    frame(&mut h, vec![pointer::moved(around(10.0))]);
    frame(&mut h, vec![pointer::moved(around(25.0))]);
    assert_eq!(h.fixture.cursor_icon(), egui::CursorIcon::Grabbing, "and holds it while it turns");
    frame(&mut h, vec![pointer::release(around(25.0))]);
    frame(&mut h, Vec::new());
    let angle = h.state().angle().rem_euclid(360.0);
    let step = BoxRules::default().rotate_step;
    let steps = angle / step;
    assert!(steps.round() >= 1.0 && (steps - steps.round()).abs() < 1e-6, "a ⇧ drag turns the box by whole rotate steps: {angle}");
    assert!((angle - 25.0).abs() > 1.0, "not by the unstepped 25° of the drag: {angle}");
    assert_eq!(h.host.borrow().events.last(), Some(&Seen::Commit));
    assert_eq!(h.host.borrow().applied, 0, "a drag on the knob applies nothing");
}

/// A linked corner dragged inward along one axis, the other barely moving, still shrinks both sides in proportion
/// (#4477): the box does not freeze because one axis did not shrink.
#[trial]
fn a_linked_corner_dragged_inward_along_one_axis_shrinks_both_sides() {
    let mut h = upright();
    drag(&mut h, Point::new(300.0, 220.0), Point::new(220.0, 222.0));
    let quad = h.state().quad;
    let (width, height) = (quad[2].x - quad[0].x, quad[2].y - quad[0].y);
    assert_eq!(quad[0], Point::new(RECT.x0, RECT.y0), "the opposite corner stays: {quad:?}");
    assert!(width < RECT.width() - 1.0 && height < RECT.height() - 1.0, "both sides shrink: {width} by {height}");
    assert!((width / height - RECT.width() / RECT.height()).abs() < 1e-6, "in proportion: {width} by {height}");
    // PLAN: the framework scales a linked corner by the drag's projection on the anchor–corner diagonal (here 0.736 of
    // the box); production scaled by the larger axis share (0.6, the 40 % the app test asserted). The rule is left as it is.
}

/// The document look draws the eight corner and side handles as circles, where the default draws squares.
#[trial]
fn document_look_handles_are_circles() {
    let circles = |look: BoxLook| {
        let mut h = harness(BoxState::from_rect(RECT), |config| config.look = look);
        h.fixture.frame_shapes().iter().filter(|shape| matches!(shape, egui::Shape::Circle(_))).count()
    };
    // Each handle is a filled circle and its stroke.
    assert_eq!(circles(BoxLook::Document), circles(BoxLook::Standard) + 16, "the four corners and four sides are circles");
}

/// A path stroke's colour when it is one colour.
fn solid(color: &egui::epaint::ColorMode) -> Option<egui::Color32> {
    match color {
        egui::epaint::ColorMode::Solid(color) => Some(*color),
        _ => None,
    }
}

/// The colours of every stroke the box paints.
fn stroke_colors(shapes: &[Shape]) -> Vec<egui::Color32> {
    let mut colors = Vec::new();
    for shape in shapes {
        match shape {
            Shape::Path(path) => colors.extend(solid(&path.stroke.color)),
            Shape::Circle(circle) => colors.push(circle.stroke.color),
            Shape::Rect(rect) => colors.push(rect.stroke.color),
            Shape::LineSegment { stroke, .. } => colors.push(stroke.color),
            Shape::Vec(inner) => colors.extend(stroke_colors(inner)),
            _ => {}
        }
    }
    colors.into_iter().filter(|color| color.a() > 0).collect()
}

/// The document look (a slide editor's selection) rims its handles and draws its frame and rotate handle in a neutral
/// colour: none of its strokes is the colour the standard look draws its frame in.
#[trial]
fn the_document_look_strokes_nothing_in_the_standard_frame_colour() {
    let shapes = |look: BoxLook| {
        let mut h = harness(BoxState::from_rect(RECT), |config| {
            config.look = look;
            config.zone = RotateZone::Handle;
            config.reference_point = false;
        });
        h.fixture.frame_shapes()
    };
    let opaque_frame = |shape: &Shape| match shape {
        Shape::Path(path) if path.closed && path.points.len() == 4 => solid(&path.stroke.color).filter(|color| color.a() == 255),
        _ => None,
    };
    let frame: Vec<egui::Color32> = shapes(BoxLook::Standard).iter().filter_map(opaque_frame).collect();
    assert!(!frame.is_empty(), "the standard look paints its frame");
    let document = stroke_colors(&shapes(BoxLook::Document));
    assert!(!document.is_empty(), "the document look paints strokes");
    assert!(document.iter().all(|color| !frame.contains(color)), "no document stroke is the standard frame's colour: {document:?} {frame:?}");
}

/// A point a host draws beside a box in the document look (a connector's site) takes the rim the box's own handles
/// take, not the standard handle's.
#[trial]
fn a_host_point_in_the_document_look_takes_the_box_handles_rim() {
    let ctx = egui::Context::default();
    let tokens = craft_ui::testing::style::tokens(craft_theme::Mode::Light, craft_theme::Contrast::Standard);
    let rims = craft_ui::testing::style::with_cx(&ctx, &tokens, craft_theme::Variant::SECONDARY, craft_theme::ControlSize::Md, |cx| {
        (BoxLook::Document.handle_look(cx).stroke.egui(), BoxLook::Standard.handle_look(cx).stroke.egui())
    });
    let (document, standard) = rims;
    assert_ne!(document, standard, "the document look's points are not rimmed as the standard look's");
    let mut h = harness(BoxState::from_rect(RECT), |config| config.look = BoxLook::Document);
    let painted = stroke_colors(&h.fixture.frame_shapes());
    assert!(painted.contains(&document), "the box's own handles take the same rim: {document:?} in {painted:?}");
}

/// A disabled box in the document look (a locked shape) fills its handles with their rim's ink, where an enabled one
/// fills them light: the lock shows on the handles.
#[trial]
fn a_disabled_document_box_fills_its_handles_with_their_rim() {
    let fills = |enabled: bool| {
        let mut h = harness(BoxState::from_rect(RECT), |config| {
            config.look = BoxLook::Document;
            config.enabled = enabled;
        });
        let shapes = h.fixture.frame_shapes();
        let fills: Vec<egui::Color32> = shapes
            .iter()
            .filter_map(|shape| match shape {
                Shape::Circle(circle) if circle.fill.a() > 0 => Some(circle.fill),
                _ => None,
            })
            .collect();
        (fills, stroke_colors(&shapes))
    };
    let ((enabled, enabled_rims), (locked, locked_rims)) = (fills(true), fills(false));
    assert!(!enabled.is_empty() && !locked.is_empty(), "both boxes paint filled handles");
    assert!(enabled.iter().all(|fill| !enabled_rims.contains(fill)), "an enabled box's handles are light: {enabled:?} {enabled_rims:?}");
    assert!(locked.iter().all(|fill| locked_rims.contains(fill)), "a locked box's handles take their rim's ink: {locked:?} {locked_rims:?}");
}

/// A host's handle side draws the corner and side handles at that side: a larger side draws a larger square.
#[trial]
fn a_host_handle_side_sets_the_drawn_handle_square() {
    let corner_side = |side: Option<f32>| {
        let mut h = harness(BoxState::from_rect(RECT), |config| config.handle_side = side);
        let corner = h.screen(Point::new(RECT.x1, RECT.y1));
        let sides: Vec<f32> = h
            .fixture
            .frame_shapes()
            .iter()
            .filter_map(|shape| match shape {
                Shape::Rect(square) if (square.rect.center() - corner).length() < 0.5 => Some(square.rect.width()),
                _ => None,
            })
            .collect();
        sides.into_iter().fold(0.0, f32::max)
    };
    let (small, large) = (corner_side(Some(4.0)), corner_side(Some(12.0)));
    assert!(small > 0.0, "the corner handle is drawn as a square");
    assert!(large > small, "a larger side draws a larger square: {large} against {small}");
}

/// A host handle side that is zero, negative or not finite draws the theme's handle and keeps the theme's reach.
#[trial]
fn an_unusable_host_handle_side_uses_the_themes() {
    let corner_side = |side: Option<f32>| {
        let mut h = harness(BoxState::from_rect(RECT), |config| config.handle_side = side);
        let corner = h.screen(Point::new(RECT.x1, RECT.y1));
        h.fixture
            .frame_shapes()
            .iter()
            .filter_map(|shape| match shape {
                Shape::Rect(square) if (square.rect.center() - corner).length() < 0.5 => Some(square.rect.width()),
                _ => None,
            })
            .collect::<Vec<f32>>()
    };
    let theme = corner_side(None);
    assert!(!theme.is_empty(), "the theme's corner handle is drawn");
    // 3 points in from the bottom right corner on both axes: inside the theme's handle reach.
    let near = Point::new(RECT.x1 - 3.0, RECT.y1 - 3.0);
    for side in [0.0, -6.0, f32::NAN, f32::INFINITY, f32::NEG_INFINITY] {
        assert_eq!(corner_side(Some(side)), theme, "a side of {side} draws the theme's corner handle");
        let mut h = harness(BoxState::from_rect(RECT), |config| {
            config.rules = free_rules();
            config.handle_side = Some(side);
        });
        hover(&mut h, near);
        assert_eq!(h.host.borrow().hovered, Some(BoxPart::Corner(2)), "a side of {side} keeps the theme's reach");
        // Far outside the theme's reach: an infinite side must not widen the reach to the whole canvas.
        let mut far = harness(BoxState::from_rect(RECT), |config| {
            config.rules = free_rules();
            config.handle_side = Some(side);
        });
        hover(&mut far, Point::new(RECT.x1 + 60.0, RECT.y1 + 60.0));
        assert_ne!(far.host.borrow().hovered, Some(BoxPart::Corner(2)), "a side of {side} does not widen the reach");
    }
}

/// A large host handle takes a press anywhere on its square, also past the theme's reach, and the press drags it.
#[trial]
fn a_press_just_inside_a_large_handles_edge_grabs_it() {
    // 7 points in from the bottom right corner on both axes: inside a 16 point square, about 9.9 from its centre.
    let near_edge = Point::new(RECT.x1 - 7.0, RECT.y1 - 7.0);
    let mut theme = harness(BoxState::from_rect(RECT), |config| config.rules = free_rules());
    hover(&mut theme, near_edge);
    assert_ne!(theme.host.borrow().hovered, Some(BoxPart::Corner(2)), "past the theme's handle reach");

    let mut h = harness(BoxState::from_rect(RECT), |config| {
        config.rules = free_rules();
        config.handle_side = Some(16.0);
    });
    hover(&mut h, near_edge);
    assert_eq!(h.host.borrow().hovered, Some(BoxPart::Corner(2)), "on the large handle's square");
    drag(&mut h, near_edge, Point::new(RECT.x1 + 13.0, RECT.y1 + 13.0));
    let quad = h.state().quad;
    assert!(quad[2].x > RECT.x1 + 1.0 && quad[2].y > RECT.y1 + 1.0, "the corner moved with the drag: {quad:?}");
    assert_eq!(quad[0], Point::new(RECT.x0, RECT.y0), "the opposite corner stayed: {quad:?}");
}

/// A slow drag smaller than slop moves a line's free end by the drag, also from beside its middle, where a click does
/// nothing, a slow one included.
#[trial]
fn a_slow_small_drag_moves_a_free_line_end() {
    let (from, to) = (Point::new(RECT.x0, RECT.y1), Point::new(RECT.x1, RECT.y0));
    let line = || {
        harness(BoxState::from_rect(RECT), |config| {
            config.reference_point = false;
            config.zone = RotateZone::Band;
            config.line = Some(LineLook::new(from, to).ends(LineEnds::Free));
        })
    };
    let slowly = |off: Vec2, by: Vec2| {
        let mut h = line();
        let at = h.screen(to) + off;
        h.fixture.drag_slowly_at(at, by).settle();
        let host = h.host.borrow();
        host.line_ends.last().map(|drag| drag.at)
    };
    let (off, drift) = (by(3.0, 0.0), by(0.0, 1.0));
    assert_eq!(slowly(off, Vec2::ZERO), None, "a slow click moves nothing");
    let (centred, beside) = (slowly(Vec2::ZERO, drift).expect("a move"), slowly(off, drift).expect("a move"));
    assert!((centred - beside).hypot() < 0.01, "the end moves by the drift alone: {beside:?}, {centred:?} from its middle");

    let mut h = line();
    let (at, by) = (h.screen(to), by(2.0, 2.0));
    h.fixture.drag_at(at, by).settle();
    assert!(h.host.borrow().line_ends.is_empty(), "a click moves nothing");
    h.fixture.advance(1.0).drag_slowly_at(at, by).settle();
    let host = h.host.borrow();
    let last = host.line_ends.last().expect("the drag is reported");
    assert!(last.phase == GesturePhase::Commit && last.end == LineEnd::To && last.at != to, "{last:?}");
}

/// A slow drag smaller than slop moves a line's side handle too, where a click does nothing, a slow one included.
#[trial]
fn a_slow_small_drag_moves_a_lines_side_handle() {
    let (from, to) = (Point::new(RECT.x0, RECT.y1), Point::new(RECT.x1, RECT.y0));
    let (middle, across) = (from.midpoint(to), kurbo_vec(12.0, 18.0));
    let handle = middle + across;
    let line = || {
        harness(BoxState::from_rect(RECT), |config| {
            config.reference_point = false;
            config.zone = RotateZone::Band;
            config.line = Some(LineLook::new(from, to).ends(LineEnds::Free).with_sides(Some([middle - across, handle])));
        })
    };
    let by = by(2.0, 2.0);
    let mut h = line();
    let at = h.screen(handle);
    h.fixture.drag_at(at, by).settle();
    h.fixture.advance(1.0).drag_slowly_at(at, Vec2::ZERO).settle();
    assert!(h.host.borrow().line_sides.is_empty(), "a click moves nothing");
    h.fixture.advance(1.0).drag_slowly_at(at, by).settle();
    let host = h.host.borrow();
    let last = host.line_sides.last().expect("the drag is reported");
    assert!(last.phase == GesturePhase::Commit && last.side == LineSide::Right && last.at != handle, "{last:?}");
}

/// A middle drag over an open box pans the canvas by the distance dragged, wherever on the box or beside it the press
/// starts, and the box reports no edit, no apply and no discard.
#[trial]
fn a_middle_drag_over_the_box_pans_the_canvas_and_leaves_the_box() {
    let centre = RECT.center();
    for (place, at) in [
        ("inside", Point::new(centre.x + 30.0, centre.y + 20.0)),
        ("the reference point", centre),
        ("a corner", Point::new(RECT.x1, RECT.y1)),
        ("a side", Point::new(RECT.x1, centre.y + 25.0)),
        ("outside", Point::new(RECT.x1 + 60.0, RECT.y1 + 40.0)),
    ] {
        let view = Rc::new(Cell::new(CanvasView::new(egui::Rect::NOTHING, centre, 1.0)));
        let reported = Rc::new(Cell::new(0));
        let (kept, count) = (Rc::clone(&view), Rc::clone(&reported));
        let mut fixture = Fixture::new(move |ui| {
            let mut given = kept.get();
            given.rect = ui.available_rect_before_wrap();
            let shown = Canvas::new("Document")
                .view(given)
                .show(ui, |ui, body| TransformBox::new("Free Transform", Bind::given(BoxState::from_rect(RECT)), RECT, 0.0).show_at(ui, body.rect));
            kept.set(shown.output.view.unwrap_or(given));
            if let Some(output) = shown.inner {
                count.set(count.get() + output.edit.events.iter().count() + usize::from(output.apply.is_some()) + usize::from(output.discard));
            }
        });
        fixture.settle();
        let (from, by) = (view.get().to_screen(at), by(40.0, 30.0));
        let button = |pos, pressed| egui::Event::PointerButton { pos, button: egui::PointerButton::Middle, pressed, modifiers: Modifiers::NONE };
        for event in [pointer::moved(from), button(from, true), pointer::moved(from + by), button(from + by, false)] {
            fixture.frame(vec![event]);
        }
        fixture.settle();
        let panned = view.get().to_screen(at) - from;
        assert!((panned - by).length() < 0.01, "{place}: the canvas follows the drag: {panned:?}");
        assert_eq!(reported.get(), 0, "{place}: the box reports nothing");
    }
}

/// Hiding the decorative midpoint leaves the existing end handles, outline and pointer ownership intact.
#[trial]
fn a_live_line_can_hide_only_its_midpoint_widget() {
    let (from, to) = (Point::new(RECT.x0, RECT.y1), Point::new(RECT.x1, RECT.y0));
    for outline in [None, Some(BoxState::from_rect(RECT).quad)] {
        for shown in [true, false] {
            let mut h = harness(BoxState::from_rect(RECT), |config| {
                config.reference_point = false;
                config.line = Some(LineLook::new(from, to).with_outline(outline).midpoint(shown));
            });
            let mid = h.screen(from.midpoint(to));
            let corners = BoxState::from_rect(RECT).quad.map(|corner| h.screen(corner));
            let shapes = h.fixture.frame_shapes();
            let has_widget = shapes.iter().any(|shape| matches!(shape, Shape::Circle(circle) if circle.center.distance(mid) < 0.5));
            assert_eq!(has_widget, shown, "outline {outline:?}: only the enabled midpoint is painted");
            let has_outline = shapes.iter().any(|shape| {
                matches!(shape, Shape::Path(path) if path.closed
                    && path.points.len() == corners.len()
                    && path.stroke.width > 0.0
                    && solid(&path.stroke.color).is_some_and(|color| color.a() > 0)
                    && path.points.iter().zip(corners).all(|(point, corner)| point.distance(corner) < 0.5))
            });
            assert_eq!(has_outline, outline.is_some(), "midpoint shown {shown}: only the requested outline is painted");
            for end in [from, to] {
                let at = h.screen(end);
                assert!(
                    h.fixture.frame_shapes().iter().any(|shape| { matches!(shape, Shape::Rect(square) if square.rect.center().distance(at) < 0.5) }),
                    "both ends still paint"
                );
                hover(&mut h, end);
                assert!(h.host.borrow().hovered.is_some(), "both ends still take input");
            }
            hover(&mut h, from.midpoint(to));
            assert_eq!(h.host.borrow().hovered, None, "the midpoint is decorative whether shown or hidden");
        }
    }
    let mut h = harness(BoxState::from_rect(RECT), |config| {
        config.reference_point = false;
        config.line = Some(LineLook::new(from, to));
    });
    let mid = h.screen(from.midpoint(to));
    assert!(
        h.fixture.frame_shapes().iter().any(|shape| { matches!(shape, Shape::Circle(circle) if circle.center.distance(mid) < 0.5) }),
        "the constructor keeps the existing default"
    );
}

#[trial]
fn hiding_a_live_line_midpoint_preserves_box_and_free_end_drags() {
    let (from, to) = (Point::new(RECT.x0, RECT.y1), Point::new(RECT.x1, RECT.y0));
    for ends in [LineEnds::Box, LineEnds::Free] {
        let run = |shown| {
            let mut h = harness(BoxState::from_rect(RECT), |config| {
                config.rules = free_rules();
                config.reference_point = false;
                config.line = Some(LineLook::new(from, to).ends(ends).midpoint(shown));
            });
            drag(&mut h, to, to + kurbo_vec(20.0, -10.0));
            let host = h.host.borrow();
            (host.state, host.events.clone(), host.line_ends.clone())
        };
        let (shown, hidden) = (run(true), run(false));
        assert_eq!(shown, hidden, "{ends:?}: the midpoint visibility never changes an end gesture");
        if ends == LineEnds::Box {
            assert_ne!(hidden.0, BoxState::from_rect(RECT));
            assert_eq!(hidden.1.first(), Some(&Seen::Begin));
            assert_eq!(hidden.1.last(), Some(&Seen::Commit));
        } else {
            assert_eq!(hidden.0, BoxState::from_rect(RECT));
            assert_eq!(hidden.2.first().map(|drag| drag.phase), Some(GesturePhase::Begin));
            assert_eq!(hidden.2.last().map(|drag| drag.phase), Some(GesturePhase::Commit));
        }
    }
}
