//! The lanes of a scrolling body's bars: where the bars of a labeled body stand, how far the content scrolls beside
//! them, and which bars show.

use super::kept_axis::{assert_painted, painted_label, sideways};
use craft_behavior::{Axis, PartKey, PartRef, Proposal, ScrollPos, Sense};
use craft_ui::contract::{
    CellWidth, ContainerProps, DragPreview, FieldLayout, Props as _, Scroll, Show as _, ShowContainer as _, SideLabel, Sizing, THUMB, scroll_position,
};
use craft_ui::layout::BodyLayout;
use craft_ui::runtime::drag;
use craft_ui::runtime::env::{Direction, Env, Scale};
use craft_ui::testing::focus::AccessActionKind;
use craft_ui::testing::layout::in_region;
use craft_ui::testing::{Fixture, pointer, trial};
use craft_ui_test_kit::body::Slab;
use craft_ui_test_kit::contract::{Probe, Seen};
use egui::{Id, Pos2, Rect, Ui, Vec2, vec2};
use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::sync::Arc;

const ORIGIN: Pos2 = Pos2::new(40.0, 40.0);
/// What a trial drags over the body, clear of it.
const GRIP: Rect = Rect::from_min_max(Pos2::new(4.0, 4.0), Pos2::new(24.0, 24.0));
const VIEW: Vec2 = vec2(300.0, 200.0);
const BAR_X: PartKey = PartKey::new("body_scroll_x");
const BAR_Y: PartKey = PartKey::new("body_scroll_y");
const STRIP_BACK: PartKey = PartKey::new("body_scroll_strip_back");
const STRIP_FORWARD: PartKey = PartKey::new("body_scroll_strip_forward");
/// A wheel turn longer than any content here.
const TO_THE_END: f32 = 10_000.0;
/// Content larger than the view along both axes.
const LARGE: Vec2 = vec2(700.0, 600.0);
const SMALL: Vec2 = vec2(60.0, 20.0);
/// A stack that overflows the view along both axes and starts with a narrow child, so that a label stands beside it.
const STACKED: [Vec2; 2] = [SMALL, LARGE];
/// Edges that meet.
const SAME: f32 = 0.5;

/// What a trial varies of the body.
#[derive(Clone, Copy, Debug)]
struct Setup {
    scroll: Scroll,
    direction: Direction,
    /// Where the body's label is; none without one.
    label: Option<FieldLayout>,
    /// The children stand side by side rather than one under another.
    row: bool,
    /// The sizes of the two children.
    children: [Vec2; 2],
    /// The label leaves a lead slot at the row's start.
    lead: bool,
    /// A row with a longer label stands above the body, in one label column with it.
    grouped: bool,
    scale: f32,
}

impl Setup {
    /// An unlabeled left-to-right body with one large child and a small one after it.
    fn new(scroll: Scroll) -> Self {
        Setup { scroll, direction: Direction::Ltr, label: None, row: true, children: [LARGE, SMALL], lead: false, grouped: false, scale: 1.0 }
    }

    /// Shows the body as container `id` in what is left of `ui`.
    fn show(&self, ui: &mut Ui, id: Id, shown: &Shown) {
        let layout = if self.row { BodyLayout::row() } else { BodyLayout::stack() };
        let props = ContainerProps::new().layout(layout).scroll(self.scroll).sizing(Sizing::Fill).lead(self.lead);
        let props = match self.label {
            Some(layout) => props.label(SideLabel::new().layout(layout)),
            None => props,
        };
        Slab::new(props).id(id).label("Balance").show(ui, |ui, body| {
            shown.control.set(body.rect);
            let first = self.children[0] + vec2(0.0, shown.grown.get());
            Probe::new(&shown.children[0]).id_salt("first").size(first).sense(Sense::CLICK).show(ui);
            let last = Probe::new(&shown.children[1]).id_salt("last").size(self.children[1]).sense(Sense::HOVER).show(ui);
            if shown.reveal.get() {
                body.reveal_widget(&last);
            }
        });
    }
}

/// What a trial reads of the body and changes while it shows.
#[derive(Clone)]
struct Shown {
    children: [Rc<RefCell<Seen>>; 2],
    /// The rect the body's control has.
    control: Rc<Cell<Rect>>,
    /// The control of the row above a grouped body.
    above: Rc<RefCell<Seen>>,
    /// The body asks for its last child to be scrolled into view.
    reveal: Rc<Cell<bool>>,
    /// What the first child's height gains.
    grown: Rc<Cell<f32>>,
    /// The size of the area the body fills.
    view: Rc<Cell<Vec2>>,
}

/// A scrolling body that fills the view.
struct Body {
    fixture: Fixture,
    id: Id,
    rtl: bool,
    shown: Shown,
}

impl Body {
    fn new(setup: Setup) -> Self {
        Self::in_view(setup, VIEW)
    }

    /// The body in an area of `view`.
    fn in_view(setup: Setup, view: Vec2) -> Self {
        let id = Id::unique("scroll lanes");
        let shown = Shown {
            children: Default::default(),
            control: Rc::new(Cell::new(Rect::NOTHING)),
            above: Rc::default(),
            reveal: Rc::default(),
            grown: Rc::default(),
            view: Rc::new(Cell::new(view)),
        };
        let handed = shown.clone();
        let mut fixture = Fixture::new(move |ui| {
            let grip = ui.interact(GRIP, ui.scope_id().with("grip"), egui::Sense::drag());
            if grip.drag_started() {
                drag::start(ui.ctx(), grip.id, &Env::of(ui).view(), Arc::new(()), Vec::new(), DragPreview::None);
            }
            in_region(ui, Rect::from_min_size(ORIGIN, handed.view.get()), |ui| {
                if !setup.grouped {
                    return setup.show(ui, id, &handed);
                }
                Slab::new(ContainerProps::new().label_column(true).sizing(Sizing::Fill)).id_salt("group").show(ui, |ui, _| {
                    let row = ContainerProps::new().label(SideLabel::new()).lead(true).sizing(Sizing::FillWidth);
                    Slab::new(row).id_salt("above").label("A longer label").show(ui, |ui, _| {
                        Probe::new(&handed.above).id_salt("above control").show(ui);
                    });
                    setup.show(ui, id, &handed);
                });
            });
        });
        fixture.scale(Scale::new(setup.scale)).room(VIEW + ORIGIN.to_vec2() * 2.0).direction(setup.direction).settle();
        Body { fixture, id, rtl: setup.direction == Direction::Rtl, shown }
    }

    fn part(&self, part: impl Into<PartRef>) -> Option<Rect> {
        self.fixture.part_rect(self.id, part)
    }

    fn bar(&self, bar: PartKey) -> Rect {
        self.part(bar).unwrap_or_else(|| panic!("{bar:?} shows"))
    }

    fn child(&self, at: usize) -> Rect {
        self.shown.children[at].borrow().rect
    }

    /// Presses on the first child so far.
    fn presses(&self) -> u32 {
        self.shown.children[0].borrow().activations
    }

    /// Turns the wheel to the end of the content along both axes.
    fn wheel_to_the_end(&mut self) {
        let over = Rect::from_min_size(ORIGIN, VIEW).center();
        let toward_end = if self.rtl { TO_THE_END } else { -TO_THE_END };
        self.fixture.frame(vec![pointer::moved(over)]).frame(vec![pointer::wheel(-TO_THE_END)]).settle();
        self.fixture.frame(vec![sideways(toward_end)]).settle();
    }

    /// The far corner of the content is at the corner the bars leave, not under them and not short of them.
    fn assert_at_the_end(&self, case: &str) {
        let (across, upright) = (self.bar(BAR_X), self.bar(BAR_Y));
        let content = self.child(0).union(self.child(1));
        assert!((content.bottom() - across.top()).abs() <= SAME, "{case}: the content ends above the horizontal bar: {content:?} {across:?}");
        let (end, lane) = if self.rtl { (content.left(), upright.right()) } else { (content.right(), upright.left()) };
        assert!((end - lane).abs() <= SAME, "{case}: the content ends beside the vertical bar: {content:?} {upright:?}");
    }
}

/// The bars of a labeled body stand along its control: clear of the label, painted where they are pressed, and a drag
/// on the painted thumb scrolls.
#[trial]
fn the_bars_of_a_labeled_body_are_pressed_where_they_are_painted() {
    for direction in [Direction::Ltr, Direction::Rtl] {
        for layout in [FieldLayout::Above, FieldLayout::Beside] {
            for scale in [1.0, 2.0] {
                let setup = Setup { direction, label: Some(layout), row: false, children: STACKED, scale, ..Setup::new(Scroll::both()) };
                let mut body = Body::new(setup);
                let label = painted_label(&body.fixture);
                for (bar, axis) in [(BAR_X, Axis::X), (BAR_Y, Axis::Y)] {
                    let track = body.bar(bar);
                    let clear = match layout {
                        FieldLayout::Above => track.top() >= label.bottom() - SAME,
                        _ if direction == Direction::Rtl => track.right() <= label.left() + SAME,
                        _ => track.left() >= label.right() - SAME,
                    };
                    assert!(clear, "{setup:?}: the {axis:?} track {track:?} clears the label {label:?}");
                    let thumb = body.part(bar.at(THUMB)).expect("the thumb shows");
                    let painted = assert_painted(&mut body.fixture, thumb, axis);
                    let by = match axis {
                        Axis::X if direction == Direction::Rtl => vec2(-20.0, 0.0),
                        Axis::X => vec2(20.0, 0.0),
                        _ => vec2(0.0, 20.0),
                    };
                    body.fixture.drag_at(painted.center(), by).settle();
                    let offset = scroll_position(body.fixture.ctx(), body.id);
                    let moved = if axis == Axis::X { offset.x } else { offset.y };
                    assert!(moved > 0.0, "{setup:?}: a drag on the painted {axis:?} thumb scrolls");
                }
            }
        }
    }
}

/// The bars stand at the edges of the control the label leaves, wherever the label is: with a lead slot before it, and
/// in a label column another row widens, where the two controls start together.
#[trial]
fn the_bars_stand_at_the_edges_of_the_labeled_control() {
    let plain = Setup { row: false, children: STACKED, ..Setup::new(Scroll::both()) };
    let labels = [
        FieldLayout::Above,
        FieldLayout::Caption(CellWidth::Fixed(VIEW.x / 2.0)),
        FieldLayout::Beside,
        FieldLayout::After,
        FieldLayout::Line,
        FieldLayout::Inside,
    ];
    let mut setups: Vec<Setup> = labels.into_iter().map(|label| Setup { label: Some(label), ..plain }).collect();
    setups.push(Setup { label: Some(FieldLayout::Beside), lead: true, ..plain });
    setups.push(Setup { label: Some(FieldLayout::Beside), grouped: true, ..plain });
    for setup in setups {
        for direction in [Direction::Ltr, Direction::Rtl] {
            let setup = Setup { direction, ..setup };
            let body = Body::new(setup);
            let (across, upright, control) = (body.bar(BAR_X), body.bar(BAR_Y), body.shown.control.get());
            let bars = across.union(upright);
            assert!(
                (bars.min - control.min).abs().max_elem() <= SAME && (bars.max - control.max).abs().max_elem() <= SAME,
                "{setup:?}: the bars {across:?} and {upright:?} stand at the edges of {control:?}"
            );
            let (start, lane, end) = if body.rtl {
                (across.right() - control.right(), across.left() - upright.right(), upright.left() - control.left())
            } else {
                (across.left() - control.left(), across.right() - upright.left(), upright.right() - control.right())
            };
            assert!(start.abs() <= SAME && lane.abs() <= SAME, "{setup:?}: {across:?} runs from the control's start to {upright:?}");
            assert!((across.bottom() - control.bottom()).abs() <= SAME, "{setup:?}: {across:?} stands at the bottom of {control:?}");
            assert!(
                end.abs() <= SAME && (upright.top() - control.top()).abs() <= SAME && (upright.bottom() - control.bottom()).abs() <= SAME,
                "{setup:?}: {upright:?} runs along the control's end edge"
            );
            if setup.grouped {
                let above = body.shown.above.borrow().rect;
                let together = if body.rtl { above.right() - control.right() } else { above.left() - control.left() };
                assert!(together.abs() <= SAME, "{setup:?}: {control:?} starts where {above:?} does");
            }
        }
    }
}

/// A press in a bar's lane is the bar's, not that of the content that runs on past it.
#[trial]
fn a_press_on_a_bar_does_not_reach_the_content() {
    for direction in [Direction::Ltr, Direction::Rtl] {
        for bar in [BAR_X, BAR_Y] {
            let mut body = Body::new(Setup { direction, ..Setup::new(Scroll::both()) });
            let (track, thumb) = (body.bar(bar), body.part(bar.at(THUMB)).expect("the thumb shows"));
            // Past the thumb, at the far end of the track.
            let past = if bar == BAR_Y { track.center_bottom() } else { track.left_center() + (track.right_center() - thumb.center()) };
            let past = track.shrink(track.size().min_elem() / 2.0 - SAME).clamp(past);
            body.fixture.click_at(past).settle();
            assert_eq!(body.presses(), 0, "{direction:?}, {bar:?}: the content takes no press at {past:?}");
            assert_ne!(scroll_position(body.fixture.ctx(), body.id), ScrollPos::default(), "{direction:?}, {bar:?}: the press scrolls");
        }
    }
}

/// A scroll action in the frame that makes the body smaller pages by the smaller view, as it does in a body that small.
#[trial]
fn a_scroll_action_pages_by_the_view_of_its_own_frame() {
    let small = VIEW / 2.0;
    let paged = |body: &mut Body| {
        let node = body.fixture.node_of(body.id).expect("the body has a node");
        body.shown.view.set(small);
        body.fixture.access(AccessActionKind::ScrollDown, &node).settle();
        scroll_position(body.fixture.ctx(), body.id).y
    };
    let (shrunk, settled) = (paged(&mut Body::new(Setup::new(Scroll::both()))), paged(&mut Body::in_view(Setup::new(Scroll::both()), small)));
    assert!(settled > 0.0 && (shrunk - settled).abs() <= f64::from(SAME), "{shrunk} pages as far as {settled}");
}

/// The strips start below the label, and resting on the lower strip scrolls toward the end.
#[trial]
fn the_strips_of_a_labeled_body_start_below_its_label() {
    let mut body = Body::new(Setup { label: Some(FieldLayout::Above), row: false, ..Setup::new(Scroll::vertical().strips()) });
    let (label, strip) = (painted_label(&body.fixture), body.part(STRIP_BACK).expect("the strip shows"));
    assert!(strip.top() >= label.bottom() - SAME, "{strip:?} is below {label:?}");
    let forward = body.part(STRIP_FORWARD).expect("the lower strip shows");
    let before = scroll_position(body.fixture.ctx(), body.id).y;
    body.fixture.frame(vec![pointer::moved(forward.center())]).idle(3);
    assert!(scroll_position(body.fixture.ctx(), body.id).y > before, "resting on the lower strip scrolls toward the end");
}

/// The horizontal bar of a body with strips shows below them and scrolls it, and the content ends above the lower strip.
#[trial]
fn a_body_with_strips_keeps_its_horizontal_bar_below_them() {
    for direction in [Direction::Ltr, Direction::Rtl] {
        let mut body = Body::new(Setup { direction, ..Setup::new(Scroll::both().strips()) });
        let (forward, track) = (body.part(STRIP_FORWARD).expect("the strip shows"), body.bar(BAR_X));
        assert_eq!(body.part(BAR_Y), None, "{direction:?}: the strips stand in for the vertical bar");
        assert!(forward.bottom() <= track.top() + SAME, "{direction:?}: {forward:?} is above {track:?}");
        let thumb = body.part(BAR_X.at(THUMB)).expect("the thumb shows");
        let painted = assert_painted(&mut body.fixture, thumb, Axis::X);
        body.fixture.drag_at(painted.center(), vec2(if body.rtl { -20.0 } else { 20.0 }, 0.0)).settle();
        assert!(scroll_position(body.fixture.ctx(), body.id).x > 0.0, "{direction:?}: a drag on the thumb scrolls");
        body.wheel_to_the_end();
        let content = body.child(0);
        assert!((content.bottom() - forward.top()).abs() <= SAME, "{direction:?}: {content:?} ends above {forward:?}");
    }
}

/// An unfaded scroll paints its content without a gradient over it at either end, and still scrolls by a bar as wide as
/// the one of a scroll with fades.
#[trial]
fn an_unfaded_scroll_paints_no_gradient_over_its_content() {
    let gradients = |body: &mut Body| {
        let view = Rect::from_min_size(ORIGIN, VIEW);
        let shapes = body.fixture.frame_shapes();
        shapes.iter().filter(|shape| matches!(shape, egui::Shape::Mesh(_)) && view.intersects(shape.visual_bounding_rect())).count()
    };
    let (mut faded, mut plain) = (Body::new(Setup::new(Scroll::both())), Body::new(Setup::new(Scroll::both().unfaded())));
    for step in ["at the start", "scrolled on"] {
        assert!(gradients(&mut faded) > 0, "{step}: a scroll fades by default");
        assert_eq!(gradients(&mut plain), 0, "{step}: an unfaded one does not");
        assert_eq!(plain.bar(BAR_Y), faded.bar(BAR_Y), "{step}: the bar is the same");
        for body in [&mut faded, &mut plain] {
            let thumb = body.part(BAR_Y.at(THUMB)).expect("the thumb shows");
            let before = scroll_position(body.fixture.ctx(), body.id).y;
            body.fixture.drag_at(thumb.center(), vec2(0.0, 20.0)).settle();
            assert!(scroll_position(body.fixture.ctx(), body.id).y > before, "{step}: a drag on the thumb scrolls");
        }
    }
}

/// A body too short for its strips and the horizontal bar shows the strips alone, and content short enough to need no
/// strips keeps the bar.
#[trial]
fn a_body_too_short_for_strips_and_a_bar_shows_the_strips_alone() {
    let setup = Setup::new(Scroll::both().strips());
    let body = Body::new(setup);
    let strip = body.part(STRIP_FORWARD).expect("the strip shows").height();
    for (height, bar) in [(strip * 3.0, false), (strip * 3.0 + body.bar(BAR_X).height() + SAME, true)] {
        let body = Body::in_view(setup, vec2(VIEW.x, height));
        assert!((body.part(STRIP_FORWARD).expect("the strip shows").height() - strip).abs() <= SAME, "{height} high: the strips are whole");
        assert_eq!(body.part(BAR_X).is_some(), bar, "{height} high: the bar shows: {bar}");
    }
    // Content that overflows only once the bar takes its lane: the strips are whole here too.
    let snug = vec2(LARGE.x, strip * 3.0 - body.bar(BAR_X).height() / 2.0);
    let snug = Body::in_view(Setup { children: [snug, SMALL * 0.1], ..setup }, vec2(VIEW.x, strip * 3.0));
    let shown = snug.part(STRIP_FORWARD).expect("the strip shows").height();
    assert!((shown - strip).abs() <= SAME, "content that overflows beside the bar: the strips are whole: {shown} of {strip}");
    assert_eq!(snug.part(BAR_X), None, "content that overflows beside the bar: the strips show alone");
    let low = Body::in_view(Setup { children: [vec2(LARGE.x, strip), SMALL * 0.1], ..setup }, vec2(VIEW.x, strip * 3.0));
    assert!(low.part(STRIP_FORWARD).is_none() && low.part(BAR_X).is_some(), "content that needs no strips keeps the bar");
}

/// The wheel, over the label too, brings the last of the content to the bars' edges.
#[trial]
fn the_wheel_brings_the_end_of_the_content_out_of_the_bars_lanes() {
    for direction in [Direction::Ltr, Direction::Rtl] {
        for label in [None, Some(FieldLayout::Above), Some(FieldLayout::Beside)] {
            for scale in [1.0, 2.0] {
                let setup = Setup { direction, label, row: false, children: STACKED, scale, ..Setup::new(Scroll::both()) };
                let mut body = Body::new(setup);
                body.wheel_to_the_end();
                body.assert_at_the_end(&format!("{setup:?}"));
            }
        }
    }
    let mut body = Body::new(Setup { label: Some(FieldLayout::Above), ..Setup::new(Scroll::both()) });
    let label = painted_label(&body.fixture).center();
    body.fixture.frame(vec![pointer::moved(label)]).frame(vec![pointer::wheel(-TO_THE_END)]).settle();
    assert!(scroll_position(body.fixture.ctx(), body.id).y > 0.0, "the wheel over the label scrolls the body");
}

/// A thumb dragged to the end of its track, and the scroll actions of assistive technology, end where the wheel does.
#[trial]
fn a_thumb_and_the_access_actions_reach_the_end_of_the_content() {
    let mut dragged = Body::new(Setup::new(Scroll::both()));
    for (bar, by) in [(BAR_X, vec2(VIEW.x, 0.0)), (BAR_Y, vec2(0.0, VIEW.y))] {
        let thumb = dragged.part(bar.at(THUMB)).expect("the thumb shows");
        dragged.fixture.drag_at(thumb.center(), by).settle();
        let (track, thumb) = (dragged.bar(bar), dragged.part(bar.at(THUMB)).expect("the thumb shows"));
        assert!((track.max - thumb.max).abs().max_elem() <= SAME, "the thumb is at the end of its track: {thumb:?} in {track:?}");
    }
    dragged.assert_at_the_end("dragged");

    let mut paged = Body::new(Setup::new(Scroll::both()));
    let node = paged.fixture.node_of(paged.id).expect("the body has a node");
    let pages = (LARGE.x / VIEW.x).ceil().max((LARGE.y / VIEW.y).ceil()) as usize + 2;
    for _ in 0..pages {
        paged.fixture.access(AccessActionKind::ScrollDown, &node).settle();
        paged.fixture.access(AccessActionKind::ScrollRight, &node).settle();
    }
    paged.assert_at_the_end("paged");
}

/// A drag held in the far half of what the bars leave of a small body scrolls it on, though that point is in the near
/// half of the whole body. So does one held over the lane past it, one below the strips, and one in the far half of a
/// body its lane fills.
#[trial]
fn a_drag_held_over_the_far_half_of_the_content_scrolls_it_on() {
    let bar = Body::new(Setup::new(Scroll::both())).bar(BAR_X).height();
    let (both, strips) = (Scroll::both(), Scroll::both().strips());
    // The body's size along the axis, and where the drag is held from its near edge. Three lanes across, the content's
    // middle is one lane from that edge and the body's one and a half.
    let cases = [
        (both, Axis::X, bar * 3.0, bar * 1.25),
        (both, Axis::Y, bar * 3.0, bar * 1.25),
        (both, Axis::X, bar * 3.0, bar * 2.5),
        (both, Axis::Y, bar * 3.0, bar * 2.5),
        (both, Axis::X, bar, bar * 0.75),
        (both, Axis::Y, bar, bar * 0.75),
        (strips, Axis::Y, VIEW.y, VIEW.y - bar / 2.0),
    ];
    for direction in [Direction::Ltr, Direction::Rtl] {
        for (scroll, axis, across, along) in cases {
            let view = if axis == Axis::X { vec2(across, VIEW.y) } else { vec2(VIEW.x, across) };
            let mut body = Body::in_view(Setup { direction, ..Setup::new(scroll) }, view);
            let control = body.shown.control.get();
            let held = match axis {
                Axis::X if body.rtl => Pos2::new(control.right() - along, control.center().y),
                Axis::X => Pos2::new(control.left() + along, control.center().y),
                _ => Pos2::new(control.center().x, control.top() + along),
            };
            let offset = |body: &Body| {
                let at = scroll_position(body.fixture.ctx(), body.id);
                if axis == Axis::X { at.x } else { at.y }
            };
            body.fixture.drag_hold_at(GRIP.center(), held - GRIP.center());
            let before = offset(&body);
            body.fixture.idle(3);
            let after = offset(&body);
            assert!(after > before, "{direction:?}, {axis:?}, {scroll:?}: {before} to {after} at {held:?} of {control:?}");
            body.fixture.release_at(held);
        }
    }
}

/// A body measured before it shows takes the lane of its bar into account, as the shown one does.
#[trial]
fn a_measured_body_counts_the_lane_of_its_bar() {
    for (scroll, content, bar) in [(Scroll::both(), vec2(LARGE.x, SMALL.y), BAR_X), (Scroll::vertical(), vec2(SMALL.x, LARGE.y), BAR_Y)] {
        let id = Id::unique("measured lanes");
        let sizes = Rc::new(Cell::new((Vec2::ZERO, Vec2::ZERO)));
        let handed = sizes.clone();
        let mut fixture = Fixture::new(move |ui| {
            in_region(ui, Rect::from_min_size(ORIGIN, VIEW), |ui| {
                let slab = |id: Id| Slab::new(ContainerProps::new().scroll(scroll)).id(id);
                let fill = |ui: &mut Ui| {
                    Probe::new(&Rc::default()).id_salt("content").size(content).sense(Sense::HOVER).show(ui);
                };
                let measured = slab(id.with("measured")).measure_in(ui, Proposal::Size(VIEW), |ui, _| fill(ui));
                let shown = slab(id).show(ui, |ui, _| fill(ui)).output.rect.size();
                handed.set((measured, shown));
            });
        });
        fixture.room(VIEW + ORIGIN.to_vec2() * 2.0).settle();
        assert!(fixture.part_rect(id, bar).is_some(), "{scroll:?}: {bar:?} shows");
        let (measured, shown) = sizes.get();
        assert!((measured - shown).abs().max_elem() <= SAME, "{scroll:?}: measured {measured:?}, shown {shown:?}");
    }
}

/// A child scrolled into view shows whole beside the bars.
#[trial]
fn a_revealed_child_shows_beside_the_bars() {
    for direction in [Direction::Ltr, Direction::Rtl] {
        for row in [false, true] {
            let mut body = Body::new(Setup { direction, row, ..Setup::new(Scroll::both()) });
            let (across, upright, control) = (body.bar(BAR_X), body.bar(BAR_Y), body.shown.control.get());
            // What the bars leave of the body: over the horizontal track, as high as the vertical one.
            let left = Rect::from_x_y_ranges(across.x_range(), upright.top()..=across.top()).intersect(control).expand(SAME);
            assert!(!left.contains_rect(body.child(1)), "{direction:?}, row {row}: the child starts out of view");
            body.shown.reveal.set(true);
            body.fixture.frame(Vec::new()).settle();
            let last = body.child(1);
            assert!(left.contains_rect(last), "{direction:?}, row {row}: {last:?} shows whole in {left:?}");
        }
    }
}

/// Growth keeps the end above the horizontal bar while the body follows the end, and keeps the offset otherwise.
#[trial]
fn a_body_anchored_at_its_end_keeps_the_end_above_the_horizontal_bar() {
    let mut body = Body::new(Setup::new(Scroll::both().anchored_end()));
    let ends_above_the_bar = |body: &Body, case: &str| {
        let (content, across) = (body.child(0), body.bar(BAR_X));
        assert!((content.bottom() - across.top()).abs() <= SAME, "{case}: {content:?} ends above {across:?}");
    };
    ends_above_the_bar(&body, "at first");
    body.fixture.frame(vec![pointer::moved(ORIGIN + VIEW / 2.0)]).frame(vec![pointer::wheel(TO_THE_END)]).settle();
    assert!(body.child(0).bottom() > body.bar(BAR_X).bottom(), "the wheel leaves the end");
    let away = scroll_position(body.fixture.ctx(), body.id);
    body.shown.grown.set(VIEW.y);
    body.fixture.frame(Vec::new()).settle();
    assert_eq!(scroll_position(body.fixture.ctx(), body.id), away, "growth keeps the position away from the end");
    body.wheel_to_the_end();
    body.shown.grown.set(VIEW.y * 2.0);
    body.fixture.frame(Vec::new()).settle();
    ends_above_the_bar(&body, "after it grew");
}

/// Content that fits along one axis shows no bar there. The other track runs to both edges and the missing bar's
/// lane takes no press.
#[trial]
fn a_bar_that_does_not_show_takes_no_corner_and_no_press() {
    for direction in [Direction::Ltr, Direction::Rtl] {
        for (both, across, vertical) in [
            (Scroll::both(), Scroll::horizontal(), Scroll::vertical()),
            (Scroll::both().overlay(), Scroll::horizontal().overlay(), Scroll::vertical().overlay()),
        ] {
            let low = [vec2(LARGE.x, VIEW.y / 2.0), SMALL];
            let mut body = Body::new(Setup { direction, children: low, ..Setup::new(both) });
            assert_eq!(body.part(BAR_Y), None, "{direction:?}: no vertical bar is registered");
            let alone = Body::new(Setup { direction, children: low, ..Setup::new(across) }).bar(BAR_X);
            let track = body.bar(BAR_X);
            assert!(
                (track.left() - alone.left()).abs() <= SAME && (track.right() - alone.right()).abs() <= SAME,
                "{direction:?}: {track:?} runs as far as {alone:?}"
            );
            let upright = Body::new(Setup { direction, ..Setup::new(both) }).bar(BAR_Y);
            let first = body.child(0);
            body.fixture.click_at(Pos2::new(upright.center().x, first.center().y)).settle();
            assert_eq!(body.presses(), 1, "{direction:?}: the press reaches the content");

            let narrow = [vec2(VIEW.x / 2.0, LARGE.y), SMALL];
            let mut body = Body::new(Setup { direction, children: narrow, row: false, ..Setup::new(both) });
            assert_eq!(body.part(BAR_X), None, "{direction:?}: no horizontal bar is registered");
            let alone = Body::new(Setup { direction, children: narrow, row: false, ..Setup::new(vertical) }).bar(BAR_Y);
            let track = body.bar(BAR_Y);
            assert!(
                (track.top() - alone.top()).abs() <= SAME && (track.bottom() - alone.bottom()).abs() <= SAME,
                "{direction:?}: {track:?} runs as far as {alone:?}"
            );
            let horizontal = Body::new(Setup { direction, ..Setup::new(both) }).bar(BAR_X);
            let first = body.child(0);
            body.fixture.click_at(Pos2::new(first.center().x, horizontal.center().y)).settle();
            assert_eq!(body.presses(), 1, "{direction:?}: the press reaches the content");
        }
    }
}

/// Content that fits the whole body along one axis but not beside the bar of the other gets a bar there too, and its end
/// scrolls out of both lanes. Without the other bar it needs none, and an overlay bar takes no lane.
#[trial]
fn content_that_overflows_only_beside_the_other_bar_scrolls_to_its_end() {
    let full = Body::new(Setup::new(Scroll::both()));
    // Less than a lane short of the body.
    let snug = full.shown.control.get().size() - Vec2::splat(full.bar(BAR_X).height() / 2.0);
    for direction in [Direction::Ltr, Direction::Rtl] {
        // The large axis, the snug one's bar, and the content without the overflow that causes it.
        for (over, bar, fits) in [(vec2(LARGE.x, snug.y), BAR_Y, vec2(SMALL.x, snug.y)), (vec2(snug.x, LARGE.y), BAR_X, vec2(snug.x, SMALL.y))] {
            // The small child stands along the large axis, so it adds nothing to the snug one.
            let shown = |scroll: Scroll, size: Vec2| Body::new(Setup { direction, children: [size, SMALL], row: bar == BAR_Y, ..Setup::new(scroll) });
            let mut body = shown(Scroll::both(), over);
            body.wheel_to_the_end();
            body.assert_at_the_end(&format!("{direction:?}, {over:?}"));
            for (scroll, size) in [(Scroll::both(), fits), (Scroll::both().overlay(), over)] {
                assert_eq!(shown(scroll, size).part(bar), None, "{direction:?}: {size:?} fits along the axis of {bar:?}");
            }
        }
    }
}

/// Strips show when the horizontal bar leaves too little height for the content.
#[trial]
fn content_that_overflows_only_above_the_horizontal_bar_shows_strips() {
    let full = Body::new(Setup::new(Scroll::both()));
    let height = full.shown.control.get().height() - full.bar(BAR_X).height() / 2.0;
    for direction in [Direction::Ltr, Direction::Rtl] {
        for (width, strips) in [(LARGE.x, true), (SMALL.x, false)] {
            let body = Body::new(Setup { direction, children: [vec2(width, height), SMALL], ..Setup::new(Scroll::both().strips()) });
            assert_eq!(body.part(BAR_X).is_some(), strips, "{direction:?}: width {width} needs a horizontal bar: {strips}");
            for strip in [STRIP_BACK, STRIP_FORWARD] {
                assert_eq!(body.part(strip).is_some(), strips, "{direction:?}: width {width} needs {strip:?}: {strips}");
            }
        }
    }
}

/// A body smaller than a bar's thickness has no inverted tracks.
#[trial]
fn small_views_have_no_inverted_tracks() {
    let full = Body::new(Setup::new(Scroll::both()));
    let narrow = full.bar(BAR_Y).width() / 2.0;
    let short = full.bar(BAR_X).height() / 2.0;
    for direction in [Direction::Ltr, Direction::Rtl] {
        for view in [vec2(narrow, VIEW.y), vec2(VIEW.x, short), vec2(narrow, short)] {
            let body = Body::in_view(Setup { direction, ..Setup::new(Scroll::both()) }, view);
            let control = body.shown.control.get();
            assert!(control.width() < narrow * 2.0 || control.height() < short * 2.0, "{control:?} is smaller than a bar");
            assert!(body.part(BAR_X).is_some() || body.part(BAR_Y).is_some(), "{direction:?}, {view:?}: at least one bar shows");
            for bar in [BAR_X, BAR_Y] {
                if let Some(track) = body.part(bar) {
                    assert!(track.is_positive(), "{direction:?}, {view:?}: {bar:?} has a positive track {track:?}");
                    assert!(control.expand(SAME).contains_rect(track), "{direction:?}, {view:?}: {bar:?} track {track:?} lies in {control:?}");
                }
            }
        }
    }
}
