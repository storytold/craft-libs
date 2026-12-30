//! Trials of the step lane: one press is one gesture over every step it crosses, a bar takes its value where the
//! pointer crossed it, and the steps join the 2-D grid of the body they are shown in.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use craft_audio::ui::step_lane::{StepCells, StepEdit, StepFace, StepLane, StepValue};
use craft_behavior::nav::NavShape;
use craft_behavior::{EditEvent, GesturePhase, Metrics, PartKey, PartRef, Roving, Sense};
use craft_ui::buttons::Button;
use craft_ui::contract::{Common, Component, Container, ContainerProps, Cx, Props as _, Role, Scroll, Show as _, ShowContainer as _, Sizing};
use craft_ui::style::{ComponentStyle, StyleCx};
use craft_ui::testing::access::{Declared, NodeKey};
use craft_ui::testing::focus::AccessActionKind;
use craft_ui::testing::{Fixture, pointer, trial};
use egui::{Id, Key, Modifiers, Pos2, Rect, Response, pos2, vec2};

/// A step of a lane: `STEP.at(n)`.
const STEP: PartKey = PartKey::new("step");

/// The edits a lane reported, from every pass, in order.
type Reports = Rc<RefCell<Vec<EditEvent<StepEdit>>>>;

/// A lane under a host that applies what it reports, as the rack does, with every report kept and the lane's id.
/// `rerun` asks for a second pass in the frame of the next report.
struct Lane<T> {
    fixture: Fixture,
    steps: Rc<RefCell<Vec<T>>>,
    reports: Reports,
    id: Rc<Cell<Id>>,
    rerun: Rc<Cell<bool>>,
}

/// How a host applies a step's new value to its own list.
trait Step: Clone + 'static {
    fn cells(steps: &[Self]) -> StepCells<'_>;
    fn apply(&mut self, value: StepValue);
}

impl Step for bool {
    fn cells(steps: &[bool]) -> StepCells<'_> {
        StepCells::Toggles(steps)
    }

    fn apply(&mut self, value: StepValue) {
        if let StepValue::On(on) = value {
            *self = on;
        }
    }
}

impl Step for Option<f64> {
    fn cells(steps: &[Option<f64>]) -> StepCells<'_> {
        StepCells::Values(steps)
    }

    fn apply(&mut self, value: StepValue) {
        if let (Some(step), StepValue::Value(value)) = (self.as_mut(), value) {
            *step = value;
        }
    }
}

impl<T: Step> Lane<T> {
    fn new(initial: Vec<T>, face: StepFace) -> Self {
        let steps = Rc::new(RefCell::new(initial));
        let reports: Reports = Rc::new(RefCell::new(Vec::new()));
        let id = Rc::new(Cell::new(Id::NULL));
        let rerun = Rc::new(Cell::new(false));
        let (held, reported, owner, request) = (steps.clone(), reports.clone(), id.clone(), rerun.clone());
        let mut fixture = Fixture::new(move |ui| {
            let shown = held.borrow().clone();
            let out = StepLane::new("Kick, channel 1", T::cells(&shown)).face(face).show(ui);
            owner.set(out.response.id);
            let Some(edit) = out.edit else { return };
            // The host shows what the press reached; a cancel lands on the values it began from.
            if let Some(changed) = edit.value().or_else(|| edit.landed()) {
                let mut steps = held.borrow_mut();
                for (n, value) in &changed.changed {
                    if let Some(step) = steps.get_mut(*n) {
                        step.apply(*value);
                    }
                }
            }
            reported.borrow_mut().push(edit);
            if request.replace(false) {
                ui.ctx().request_discard("the trial runs the reporting pass again");
            }
        });
        fixture.room(vec2(480.0, 120.0)).settle();
        Lane { fixture, steps, reports, id, rerun }
    }

    /// The rect of step `n`'s part.
    fn rect(&self, n: usize) -> Rect {
        self.fixture.part(self.id.get(), STEP.at(n as u64)).unwrap_or_else(|| panic!("step {n} has a part")).rect
    }

    /// The middle of step `n`.
    fn center(&self, n: usize) -> Pos2 {
        self.rect(n).center()
    }

    /// The reports since the last call.
    fn take(&self) -> Vec<EditEvent<StepEdit>> {
        std::mem::take(&mut *self.reports.borrow_mut())
    }
}

/// The phases of `events`, in order.
fn phases(events: &[EditEvent<StepEdit>]) -> Vec<GesturePhase> {
    events.iter().filter_map(EditEvent::phase).collect()
}

/// Each `Update` of `events`, its changes in report order.
fn updates(events: &[EditEvent<StepEdit>]) -> Vec<Vec<(usize, StepValue)>> {
    events
        .iter()
        .filter(|event| event.phase() == Some(GesturePhase::Update))
        .filter_map(|event| event.value())
        .map(|edit| edit.changed.clone())
        .collect()
}

/// Inset toggles leave space between the painted rows while keeping the whole cell available to a sweep.
#[trial]
fn an_inset_step_groups_the_beats_and_still_takes_a_press_outside_its_paint() {
    let mut lane = Lane::new(vec![false; 8], StepFace::InsetToggles);
    let (first, next_beat) = (lane.rect(0), lane.rect(4));
    let shapes = lane.fixture.frame_shapes();
    let face = |target: Rect| {
        shapes
            .iter()
            .find_map(|shape| match shape {
                egui::Shape::Rect(r) if r.fill.a() > 0 && target.contains_rect(r.rect) && r.rect.contains(target.center()) => Some((r.rect, r.fill)),
                _ => None,
            })
            .expect("the inset step face")
    };
    let (pad, fill) = face(first);
    assert_ne!(fill, face(next_beat).1, "the second beat is distinct from the first");
    assert!(first.top() < pad.top() && first.bottom() > pad.bottom());
    let at = pos2(first.center().x, (first.top() + pad.top()) / 2.0);
    lane.fixture.frame(vec![pointer::moved(at)]);
    lane.fixture.frame(vec![pointer::press(at)]);
    lane.fixture.frame(vec![pointer::release(at)]);
    assert!(lane.steps.borrow()[0], "the gap above the paint still belongs to the step");
}

/// A press that jumps over several steps in one pass reports each step it crossed and changed once, as one gesture; a
/// pass run again in that frame adds nothing; a step already on is not reported; a secondary sweep switches steps off.
#[trial]
fn a_fast_sweep_sets_every_crossed_step_once_in_one_gesture_and_a_rerun_adds_nothing() {
    let mut initial = vec![false; 16];
    initial[5] = true;
    let mut lane = Lane::new(initial, StepFace::Toggles);
    let (start, next, far) = (lane.center(1), lane.center(2), lane.center(9));

    lane.fixture.frame(vec![pointer::moved(start)]);
    lane.fixture.frame(vec![pointer::press(start)]);
    lane.fixture.frame(vec![pointer::moved(next)]);
    // One pass jumps from step 2 to step 9; the frame runs that pass again.
    lane.rerun.set(true);
    lane.fixture.frame(vec![pointer::moved(far)]);
    assert!(lane.fixture.passes() > 1, "the jump's frame ran again");
    lane.fixture.frame(vec![pointer::release(far)]);
    lane.fixture.frame(Vec::new());

    let events = lane.take();
    let phases = phases(&events);
    assert_eq!(phases.first(), Some(&GesturePhase::Begin), "the press begins the gesture: {phases:?}");
    assert_eq!(phases.last(), Some(&GesturePhase::Commit), "the release commits it: {phases:?}");
    let (begins, commits) =
        (phases.iter().filter(|p| **p == GesturePhase::Begin).count(), phases.iter().filter(|p| **p == GesturePhase::Commit).count());
    assert_eq!((begins, commits), (1, 1), "the whole press is one gesture: {phases:?}");
    let first = events.first().and_then(EditEvent::id);
    assert!(events.iter().all(|event| event.id() == first), "every event carries the press's gesture: {events:?}");

    let updates = updates(&events);
    let jump = updates.iter().map(Vec::len).max().unwrap_or(0);
    assert!(jump > 2, "the pass that jumped reports every step it crossed at once: {updates:?}");
    let mut reported: Vec<usize> = updates.iter().flatten().map(|(n, _)| *n).collect();
    let count = reported.len();
    reported.sort_unstable();
    reported.dedup();
    assert_eq!(reported.len(), count, "no step is reported twice, by the rerun or by a later pass: {updates:?}");
    assert!(!reported.contains(&5), "the step that was on already did not change: {reported:?}");
    assert!((1..=9).filter(|n| *n != 5).all(|n| reported.contains(&n)), "every step from the press to the release is reported: {reported:?}");
    assert!(reported.iter().all(|n| (1..=9).contains(n)), "no step outside the sweep is reported: {reported:?}");
    assert!(updates.iter().flatten().all(|(_, value)| *value == StepValue::On(true)), "a primary sweep switches steps on");
    let after = lane.steps.borrow().clone();
    assert!((1..=9).all(|n| after[n]) && !after[0] && !after[10], "the host's steps are on over the sweep only: {after:?}");

    // A secondary sweep back over the end of the row switches the steps it crosses off.
    lane.fixture.idle(30);
    let (from, to) = (lane.center(9), lane.center(6));
    lane.fixture.frame(vec![pointer::moved(from)]);
    lane.fixture.frame(vec![pointer::secondary(from, true)]);
    lane.fixture.frame(vec![pointer::moved(lane.center(8))]);
    lane.fixture.frame(vec![pointer::moved(to)]);
    lane.fixture.frame(vec![pointer::secondary(to, false)]);
    lane.fixture.frame(Vec::new());
    let erased = lane.take();
    assert!(updates_and_commit(&erased).all(|(_, value)| *value == StepValue::On(false)), "a secondary sweep switches steps off: {erased:?}");
    let after = lane.steps.borrow().clone();
    assert!((6..=9).all(|n| !after[n]) && (1..=5).all(|n| after[n]), "the secondary sweep erased what it crossed only: {after:?}");
}

/// The changes of every `Update` and `Commit` of `events`.
fn updates_and_commit(events: &[EditEvent<StepEdit>]) -> impl Iterator<Item = &(usize, StepValue)> {
    events
        .iter()
        .filter(|event| matches!(event.phase(), Some(GesturePhase::Update | GesturePhase::Commit)))
        .filter_map(EditEvent::value)
        .flat_map(|edit| edit.changed.iter())
}

/// Every step, of a toggle lane and of a bar lane, says what a press on it does (L-196): its node is hinted, so an
/// agent reading the tree finds each step explained.
#[trial]
fn every_step_of_either_face_is_hinted() {
    fn hinted<T: Step>(lane: &Lane<T>, steps: usize) -> Vec<usize> {
        let tree = lane.fixture.tree();
        (0..steps).filter(|n| tree.hinted(NodeKey::of(craft_ui::runtime::access::sub_node_id(lane.id.get(), STEP.at(*n as u64))))).collect()
    }
    let toggles = Lane::new(vec![false; 4], StepFace::Toggles);
    assert_eq!(hinted(&toggles, 4), [0, 1, 2, 3], "every toggle step is hinted");
    let bars = Lane::new(vec![Some(0.5); 4], StepFace::Bars);
    assert_eq!(hinted(&bars, 4), [0, 1, 2, 3], "every bar is hinted");
}

/// A bar sweep that rises across the row in one pass gives each bar it crossed the height where the pointer crossed the
/// bar's centre, so the values rise along the sweep, and a step with no bar stays without one.
#[trial]
fn a_bar_sweep_sets_each_crossed_bar_from_where_the_pointer_crossed_it() {
    let mut initial = vec![Some(0.5); 8];
    initial[3] = None;
    let mut lane = Lane::new(initial, StepFace::Bars);
    let (low_bar, high_bar) = (lane.rect(1), lane.rect(6));
    let low = pos2(low_bar.center().x, low_bar.bottom() - 1.0);
    let high = pos2(high_bar.center().x, high_bar.top() + 1.0);

    lane.fixture.frame(vec![pointer::moved(low)]);
    lane.fixture.frame(vec![pointer::press(low)]);
    lane.fixture.frame(vec![pointer::moved(high)]);
    lane.fixture.frame(vec![pointer::release(high)]);
    lane.fixture.frame(Vec::new());

    let events = lane.take();
    let updates = updates(&events);
    let crossed = updates.iter().max_by_key(|changes| changes.len()).cloned().unwrap_or_default();
    assert!(crossed.len() > 2, "the pass that rose across the row reports the bars it crossed: {updates:?}");
    assert!(crossed.iter().all(|(n, _)| *n != 3), "the step with no bar takes no edit: {crossed:?}");
    let mut by_step: Vec<(usize, f64)> = crossed
        .iter()
        .map(|(n, value)| match value {
            StepValue::Value(value) => (*n, *value),
            other => panic!("a bar reports a value, not {other:?}"),
        })
        .collect();
    by_step.sort_by_key(|(n, _)| *n);
    assert!(by_step.windows(2).all(|pair| pair[0].1 < pair[1].1), "a rising sweep gives rising values along the row: {by_step:?}");
    assert!(by_step.iter().all(|(_, value)| (0.0..=1.0).contains(value)), "each value is inside the range: {by_step:?}");
    assert_eq!(lane.steps.borrow()[3], None, "the empty step stays empty");
}

/// Even at zero height a present step needs a visible cap to distinguish it from an empty well.
#[trial]
fn graph_caps_clear_the_well_edges_and_cover_the_signed_centre_rule() {
    for face in [StepFace::Bars, StepFace::SignedBars] {
        let id = Rc::new(Cell::new(Id::NULL));
        let owner = id.clone();
        let mut graph = Fixture::new(move |ui| {
            let values = [Some(0.0), Some(0.5), Some(1.0), None];
            let out = StepLane::new("Level", StepCells::Values(&values)).face(face).graph_wells().show(ui);
            owner.set(out.response.id);
        });
        graph.room(vec2(480.0, 160.0)).settle();
        let shapes = graph.frame_shapes();
        let well = |n| graph.part(id.get(), STEP.at(n)).unwrap().rect;
        let top_mark = |cell: Rect| {
            shapes.iter().rev().find_map(|shape| {
                let egui::Shape::Path(path) = shape else { return None };
                let [from, to] = path.points.as_slice() else { return None };
                let line = Rect::from_two_pos(*from, *to);
                (cell.contains(line.center()) && line.width() > line.height()).then(|| line.expand(path.stroke.width / 2.0))
            })
        };
        let cap = |n| {
            let cell = well(n);
            let edge = shapes
                .iter()
                .find_map(|shape| match shape {
                    egui::Shape::Rect(r) if r.rect == cell && r.stroke.width > 0.0 => Some(r.stroke.width),
                    _ => None,
                })
                .expect("well outline");
            let mark = top_mark(cell).expect("value cap");
            assert!(cell.shrink(edge).contains_rect(mark), "{face:?} step {n} cap {mark:?} must clear the well outline");
            mark
        };
        let (low, middle, high) = (cap(0), cap(1), cap(2));
        assert!(low.top() > middle.bottom() && middle.top() > high.bottom());
        if face == StepFace::SignedBars {
            let rule = top_mark(well(3)).expect("centre rule in the empty well");
            assert!(middle.height() > rule.height(), "the signed zero cap is visible over the rule");
        } else {
            assert!(top_mark(well(3)).is_none(), "an empty well has no cap");
        }
    }
}

/// A graph with independent sliders skips the gaps and keeps keyboard and accessibility edits on the intended bar.
#[trial]
fn graph_controls_skip_empty_steps_and_report_the_requested_slider() {
    use craft_ui::testing::focus::AccessActionKind;

    let bars = Rc::new(Cell::new([Some(0.25), None, Some(0.5)]));
    let id = Rc::new(Cell::new(Id::NULL));
    let (values, owner) = (bars.clone(), id.clone());
    let mut graph = Fixture::new(move |ui| {
        let mut shown = values.get();
        let out = StepLane::new("Level", StepCells::Values(&shown))
            .bar_controls(Some(8), 0.25, &|value| format!("{} units", value * 8.0))
            .automation_key("levels")
            .show(ui);
        owner.set(out.response.id);
        if let Some(edit) = out.edit.as_ref().and_then(|event| event.value()) {
            for &(n, value) in &edit.changed {
                shown[n].apply(value);
            }
            values.set(shown);
        }
    });
    graph.room(vec2(480.0, 120.0)).settle();
    let first = graph.part(id.get(), STEP.at(0)).unwrap();
    graph.access(AccessActionKind::Focus, &first).settle();
    graph.key(Key::Tab, Modifiers::NONE);
    assert_eq!(graph.focused_stop(), Some((id.get(), Some(STEP.at(2)))));
    graph.key(Key::ArrowUp, Modifiers::NONE);
    assert_eq!(bars.get(), [Some(0.25), None, Some(0.625)]);
    let tree = graph.tree();
    assert_eq!(tree.value_of(tree.focused_key()), Some("5 units"));
    graph.key(Key::Delete, Modifiers::NONE);
    assert_eq!(bars.get()[2], Some(0.25));
    graph.access(AccessActionKind::Increment, &first).settle();
    assert_eq!(bars.get(), [Some(0.375), None, Some(0.25)]);
    graph.access(AccessActionKind::SetValue(1.0), &first).settle();
    assert_eq!(bars.get(), [Some(1.0), None, Some(0.25)]);
}

/// The style of the trial's rack body: it paints nothing.
#[derive(Clone, Debug, Default, PartialEq, ComponentStyle)]
struct RackStyle {
    #[style(metrics)]
    metrics: Metrics,
}

/// A body of lanes, one under another, whose roving group is a grid of one row per lane, as the rack's is.
#[derive(craft_ui::contract::Component, craft_ui::contract::Props)]
#[component(container, unregistered)]
struct Rack {
    #[common]
    common: Common,
    #[container]
    props: ContainerProps,
}

impl Component for Rack {
    const ROLE: Role = Role::GROUP;
    const PARTS: bool = false;
    const STOPS: bool = false;
    type Style = RackStyle;
    type Output = Response;

    fn style(_: &StyleCx<'_>, _: RackStyleKey) -> RackStyle {
        RackStyle::default()
    }

    fn sense(&self) -> Sense {
        Sense::empty()
    }

    fn finish(self, cx: Cx<'_, Self>) -> Response {
        cx.response.clone()
    }
}

impl Container for Rack {}

/// The steps of each trial lane.
const STEPS: usize = 8;

/// Inside a body whose roving group is a grid, Down from a step goes to the same step of the next lane, whose key is
/// `<lane key>.step<n>`; a lane shown alone is its own group, so Up and Down stay in it.
#[trial]
fn steps_join_the_hosts_grid_so_up_and_down_cross_lanes_and_a_lone_lane_keeps_its_own_group() {
    let lanes = Rc::new([Cell::new(Id::NULL), Cell::new(Id::NULL)]);
    let owners = lanes.clone();
    let mut rack = Fixture::new(move |ui| {
        let steps = [false; STEPS];
        let grid = Roving::new(NavShape::bounded_grid(STEPS)).row_stops(true).keeps_lead_moves();
        Rack { common: Common::new(), props: ContainerProps::new().roving(grid) }.label("Rack").show(ui, |ui, _| {
            for (row, owner) in owners.iter().enumerate() {
                let out = StepLane::new(format!("Row {row}"), StepCells::Toggles(&steps)).automation_key(format!("rack.{row}")).show(ui);
                owner.set(out.response.id);
            }
        });
    });
    rack.room(vec2(480.0, 200.0)).settle();
    let on_step = |focused: Option<(Id, Option<PartRef>)>, lane: Id| match focused {
        Some((id, Some(part))) if id == lane && part.key == STEP => part.index,
        _ => None,
    };

    rack.key(Key::Tab, Modifiers::NONE);
    assert!(on_step(rack.focused_stop(), lanes[0].get()).is_some(), "Tab enters the first lane's row: {:?}", rack.focused_stop());
    rack.key(Key::ArrowRight, Modifiers::NONE);
    let column = on_step(rack.focused_stop(), lanes[0].get()).unwrap_or_else(|| panic!("Right stays in the row: {:?}", rack.focused_stop()));
    rack.key(Key::ArrowDown, Modifiers::NONE);
    assert_eq!(on_step(rack.focused_stop(), lanes[1].get()), Some(column), "Down goes to the same step of the next lane");
    let keyed = rack.tree().find_key(&format!("rack.1.step{column}"));
    assert!(keyed.contains(&rack.tree().focused_key()), "the focused step is keyed `<lane key>.step<n>`: {keyed:?}");
    rack.key(Key::ArrowUp, Modifiers::NONE);
    assert_eq!(on_step(rack.focused_stop(), lanes[0].get()), Some(column), "Up comes back to the same step");

    // Alone, the lane is its own group: Up and Down move among its steps and never leave it for the button after it.
    let lone = Rc::new(Cell::new(Id::NULL));
    let owner = lone.clone();
    let mut alone = Fixture::new(move |ui| {
        let steps = [false; STEPS];
        owner.set(StepLane::new("Row", StepCells::Toggles(&steps)).show(ui).response.id);
        let _ = Button::new("After").show(ui);
    });
    alone.room(vec2(480.0, 120.0)).settle();
    alone.key(Key::Tab, Modifiers::NONE);
    assert!(on_step(alone.focused_stop(), lone.get()).is_some(), "Tab enters the lane: {:?}", alone.focused_stop());
    for key in [Key::ArrowDown, Key::ArrowDown, Key::ArrowUp] {
        alone.key(key, Modifiers::NONE);
        assert!(on_step(alone.focused_stop(), lone.get()).is_some(), "{key:?} keeps the focus on the lane's steps: {:?}", alone.focused_stop());
    }
}

/// A long lane in a narrow scroll area declares and describes only the steps in view, as production lays out only the
/// cells in sight (rack.rs:643); with focus on a step it keeps that step and the steps its keys move to, wherever they
/// are, so End reaches the last step and the step it lands on says its place in the whole lane (L-215).
#[trial]
fn a_long_lane_in_a_narrow_view_describes_the_steps_in_view_and_the_focused_one() {
    const LONG: usize = 64;
    let (lane, view) = (Rc::new(Cell::new(Id::NULL)), Rc::new(Cell::new(Rect::NOTHING)));
    let (owner, shown) = (lane.clone(), view.clone());
    let mut rack = Fixture::new(move |ui| {
        let steps = [false; LONG];
        let props = ContainerProps::new().sizing(Sizing::Fill).scroll(Scroll::horizontal());
        let out = Rack { common: Common::new(), props }.label("Rack").show(ui, |ui, _| {
            owner.set(StepLane::new("Row", StepCells::Toggles(&steps)).automation_key("rack.0").show(ui).response.id);
        });
        shown.set(out.rect);
    });
    rack.room(vec2(200.0, 120.0)).settle();
    let declared = |rack: &Fixture| (0..LONG).filter(|n| rack.part(lane.get(), STEP.at(*n as u64)).is_some()).collect::<Vec<_>>();
    let described = |rack: &Fixture, n: usize| !rack.tree().find_key(&format!("rack.0.step{n}")).is_empty();

    let at_rest = declared(&rack);
    assert!(!at_rest.is_empty() && at_rest.len() < LONG, "some steps but not all are declared: {at_rest:?}");
    for n in &at_rest {
        let rect = rack.part(lane.get(), STEP.at(*n as u64)).map_or(Rect::NOTHING, |part| part.rect);
        assert!(rect.intersects(view.get().expand(8.0)), "step {n} is declared because it is in view: {rect:?} {:?}", view.get());
    }
    assert!((0..LONG).all(|n| described(&rack, n) == at_rest.contains(&n)), "the steps described are the steps declared");

    rack.key(Key::Tab, Modifiers::NONE);
    rack.key(Key::End, Modifiers::NONE);
    let last = rack.focused_stop().and_then(|(_, part)| part).and_then(|part| part.index);
    assert_eq!(last, Some(LONG as u64 - 1), "End reaches the last step though it began out of view");
    assert!(described(&rack, LONG - 1), "the focused step is described");
    let place = rack.tree().position(craft_ui::runtime::access::sub_node_id(lane.get(), STEP.at(LONG as u64 - 1)));
    assert_eq!(place, Some((LONG - 1, LONG)), "the step's place counts in the whole lane, zero-based");
    let middle = LONG / 2;
    assert!(!described(&rack, middle), "a step neither in view nor a key's target is not described");
    rack.key(Key::Home, Modifiers::NONE);
    let first = rack.focused_stop().and_then(|(_, part)| part).and_then(|part| part.index);
    assert_eq!(first, Some(0), "Home goes back to the first step");
}

/// Assistive technology clicks a step, not the lane: a toggle step's node offers the click that switches it alone, a
/// value step and the lane's own node offer none.
#[trial]
fn an_accessibility_click_switches_the_step_it_names() {
    let mut lane = Lane::new(vec![false; 8], StepFace::Toggles);
    let group = lane.fixture.node_of(lane.id.get()).expect("the lane's node").node;
    assert!(!lane.fixture.tree().declares_key(group, Declared::Click), "a click on the lane would name no step");
    let step = lane.fixture.part(lane.id.get(), STEP.at(3)).expect("the fourth step");
    assert!(lane.fixture.tree().declares_key(step.node, Declared::Click), "a toggle step offers the click");
    for on in [true, false] {
        lane.fixture.access(AccessActionKind::Click, &step).settle();
        let expected: Vec<bool> = (0..8).map(|n| on && n == 3).collect();
        assert_eq!(*lane.steps.borrow(), expected, "the click switches the fourth step alone");
    }

    let bars = Lane::new(vec![Some(0.5); 4], StepFace::Bars);
    for part in 0..4 {
        let step = bars.fixture.part(bars.id.get(), STEP.at(part)).expect("a bar");
        assert!(!bars.fixture.tree().declares_key(step.node, Declared::Click), "a value step takes a value, not a click");
    }
    let group = bars.fixture.node_of(bars.id.get()).expect("the lane's node").node;
    assert!(!bars.fixture.tree().declares_key(group, Declared::Click), "nor does the lane of bars take one");
}

#[trial]
fn bars_without_bar_controls_report_a_value_and_offer_no_numeric_actions() {
    let lane = Lane::new(vec![Some(0.5), None], StepFace::Bars);
    let tree = lane.fixture.tree();
    for (n, shown) in [Some(0.5), None].into_iter().enumerate() {
        let bar = lane.fixture.part(lane.id.get(), STEP.at(n as u64)).expect("a step");
        assert_eq!(tree.numeric_of(bar.node).expect("the step has a numeric node").value, shown);
        for action in [Declared::SetValue, Declared::Increment, Declared::Decrement] {
            assert!(!tree.declares_key(bar.node, action), "step {n}: {action:?}");
        }
    }
}

/// Production LoopCraft's rack row (#108, e2d7051): inside a group that names the channel, an unlabelled lane's steps
/// are "Step n" alone, so no step repeats the channel's name.
#[trial]
fn an_unlabelled_lane_in_a_labelled_row_names_its_steps_alone() {
    let mut fixture = Fixture::new(|ui| {
        let steps = [false; 4];
        craft_ui::layout_components::Row::new().label("Kick, channel 1").show(ui, |ui, _| {
            let _ = StepLane::new("", StepCells::Toggles(&steps)).show(ui);
        });
    });
    fixture.room(vec2(480.0, 120.0)).settle();
    let step = fixture.by_label("Step 1").expect("the first step is named by its place alone");
    let tree = fixture.tree();
    let group = std::iter::successors(tree.parent_of_key(step.node), |at| tree.parent_of_key(*at))
        .find(|at| tree.role_of(*at) == Some(Role::GROUP))
        .and_then(|at| tree.name_of(at).map(str::to_owned));
    assert_eq!(group.as_deref(), Some("Kick, channel 1"), "the step sits in the row's group");
    assert!(fixture.by_label("Step 4").is_some(), "every step is named so");
}

/// A slow drag smaller than slop sets a bar where it ends, as the press sets it where it begins. On a toggle a slow
/// click switches its step once.
#[trial]
fn a_slow_press_follows_a_bar_and_clicks_a_toggle() {
    let mut bars = Lane::new(vec![Some(0.5), Some(0.5)], StepFace::default());
    let at = bars.center(0);
    bars.fixture.click_at(at).settle();
    let pressed = bars.steps.borrow()[0];
    bars.fixture.drag_slowly_at(at, vec2(0.0, -2.0)).settle();
    assert!(bars.steps.borrow()[0] > pressed, "the bar followed the pointer up: {:?} from {pressed:?}", bars.steps.borrow()[0]);
    assert_eq!(bars.steps.borrow()[1], Some(0.5), "the bar beside it stays");

    let mut toggles = Lane::new(vec![false, false], StepFace::default());
    let at = toggles.center(0);
    toggles.fixture.drag_slowly_at(at, vec2(1.0, 1.0)).settle();
    assert_eq!(*toggles.steps.borrow(), [true, false]);
}
