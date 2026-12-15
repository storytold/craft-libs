//! Trials of the step lane: one press is one gesture over every step it crosses, a bar takes its value where the
//! pointer crossed it, and the steps join the 2-D grid of the body they are shown in.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use craft_audio::ui::step_lane::{StepCells, StepEdit, StepFace, StepLane, StepValue};
use craft_behavior::nav::NavShape;
use craft_behavior::{EditEvent, GesturePhase, Metrics, PartKey, PartRef, Roving, Sense};
use craft_ui::buttons::Button;
use craft_ui::choice::{Switch, SwitchLook};
use craft_ui::contract::{Bind, Common, Component, Container, ContainerProps, Cx, Props as _, Role, Show as _, ShowContainer as _};
use craft_ui::layout_components::Row;
use craft_ui::style::{ComponentStyle, StyleCx};
use craft_ui::testing::access::NodeKey;
use craft_ui::testing::{Fixture, pointer, trial};
use craft_ui::text::{NumberFace, NumberField};
use craft_ui::value_drag::AngleDial;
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

/// Production LoopCraft's rack (`focus.rs`, the_rack_and_the_mixer_are_grids): a row is two Tab stops, its controls and
/// then its steps, and the controls are a grid of their own (`ContainerProps::roving_boundary`). Guards the row a step
/// is in (controls that join the steps' grid shift every later row), the order of the interleaved entries, and the
/// arrows of a knob and a number readout among the controls.
#[trial]
fn a_rows_controls_are_one_tab_stop_before_its_steps_and_a_grid_of_their_own() {
    let volumes = Rc::new([Cell::new(0.5), Cell::new(0.5), Cell::new(0.5)]);
    let held = volumes.clone();
    let mut rack = Fixture::new(move |ui| {
        let steps = [false; STEPS];
        let grid = Roving::new(NavShape::bounded_grid(STEPS)).row_stops(true).vertical_members(true).keeps_lead_moves();
        Rack { common: Common::new(), props: ContainerProps::new().roving(grid) }.label("Rack").show(ui, |ui, _| {
            for (row, volume) in held.iter().enumerate() {
                Row::new().label(format!("Row {row}")).show(ui, |ui, _| {
                    Row::new().roving_boundary().show(ui, |ui, _| {
                        let key = |what: &str| format!("rack.{row}.{what}");
                        let _ = Switch::new(Bind::given(true)).look(SwitchLook::Lamp).label("Audible").automation_key(key("mute")).show(ui);
                        let mut turned = volume.get();
                        let _ = AngleDial::new(Bind::bound(&mut turned))
                            .label("Volume")
                            .range(0.0..=1.0)
                            .step(0.01)
                            .automation_key(key("volume"))
                            .show(ui);
                        volume.set(turned);
                        let route = NumberField::new("Target", Bind::given(Some(2.0))).range(0.0..=9.0).face(NumberFace::Readout);
                        let _ = route.automation_key(key("insert")).show(ui);
                        let _ = Button::new("Open").automation_key(key("name")).show(ui);
                    });
                    let _ = StepLane::new("", StepCells::Toggles(&steps)).automation_key(format!("rack.{row}")).show(ui);
                });
            }
        });
    });
    rack.room(vec2(640.0, 240.0)).settle();
    let on = |rack: &Fixture, key: &str| rack.tree().find_key(key).contains(&rack.tree().focused_key());
    let (none, shift) = (Modifiers::NONE, Modifiers::SHIFT);
    let mut go = |key: Key, modifiers: Modifiers, to: &str| {
        rack.key(key, modifiers);
        assert!(on(&rack, to), "{key:?} with {modifiers:?} goes to {to}, not {:?}", rack.focused_stop());
    };

    go(Key::Tab, none, "rack.0.mute");
    go(Key::Tab, none, "rack.0.step0");
    go(Key::ArrowRight, none, "rack.0.step1");
    go(Key::ArrowDown, none, "rack.1.step1");
    go(Key::Tab, none, "rack.2.mute");
    go(Key::Tab, shift, "rack.1.step1");
    go(Key::Tab, shift, "rack.1.mute");
    // Along the controls, over the knob and the readout, and no further than the last of them.
    go(Key::ArrowRight, none, "rack.1.volume");
    let before = volumes[1].get();
    go(Key::ArrowUp, none, "rack.1.volume");
    assert!(volumes[1].get() > before, "Up turns the knob");
    go(Key::ArrowRight, none, "rack.1.insert");
    go(Key::ArrowUp, none, "rack.0.insert");
    go(Key::ArrowRight, none, "rack.0.name");
    go(Key::ArrowRight, none, "rack.0.name");
    go(Key::Tab, none, "rack.0.step1");
    go(Key::Tab, shift, "rack.0.name");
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
