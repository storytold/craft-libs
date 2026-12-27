//! Interaction and range retention in inline graphs.

use std::cell::RefCell;
use std::rc::Rc;

use craft_behavior::Selection;
use craft_timeline::ui::{
    DragEvent, GraphCurve, GraphEditor, GraphKey, GraphKeyDrag, GraphKeyMove, GraphLayout, GraphMode, GraphRange, HandleMove, KeyframeId,
    KeyframeInterpolation, TimelineView,
};
use craft_timeline::{FrameRate, Tick, TimeFormat, TimeView, format_time};
use craft_ui::contract::{Bind, Props as _, Show as _, ShowContainer as _};
use craft_ui::menu::{Menu, MenuItem};
use craft_ui::testing::pointer::{moved, secondary};
use craft_ui::testing::{Fixture, Target, trial};
use egui::{Key, Modifiers, Rect, vec2};

fn secs(value: f64) -> Tick {
    Tick::from_seconds_f64(value)
}
fn format() -> TimeFormat {
    TimeFormat::timecode(FrameRate::FPS_24)
}

#[derive(Default)]
struct Seen {
    keys: Vec<GraphKeyMove>,
    handles: Vec<HandleMove>,
    contexts: Vec<KeyframeId>,
    /// Each output's key whose menu is open; the key's menu hangs from the editor while it is reported.
    held: Vec<Option<KeyframeId>>,
    range_events: usize,
    /// Each end of a key drag, true for a cancel.
    key_ends: Vec<bool>,
}

struct Model {
    range: GraphRange,
    curves: Vec<GraphCurve>,
    view: TimeView,
    twice: bool,
    live: bool,
    hold_range: bool,
    /// The host puts the first key's outgoing handle where each update of a drag has it.
    follows: bool,
}

fn graph(layout: GraphLayout) -> (Fixture, Rc<RefCell<Model>>, Rc<RefCell<Seen>>) {
    let first =
        GraphKey::new(KeyframeId::new(1), secs(2.0), 30.0, KeyframeInterpolation::Bezier).handles((secs(1.0), 30.0), (secs(3.0), 30.0)).key("48.x");
    let second = GraphKey::new(KeyframeId::new(2), secs(6.0), 70.0, KeyframeInterpolation::Linear);
    let model = Rc::new(RefCell::new(Model {
        range: GraphRange::default(),
        curves: vec![GraphCurve::new(1, "Curve", vec![(secs(2.0), 30.0), (secs(6.0), 70.0)], vec![first, second])],
        view: TimeView::new(Tick::ZERO, 50.0),
        twice: false,
        live: false,
        hold_range: false,
        follows: false,
    }));
    let seen = Rc::new(RefCell::new(Seen::default()));
    let (shown, captured) = (model.clone(), seen.clone());
    let mut fixture = Fixture::new(move |ui| {
        let mut model = shown.borrow_mut();
        if model.twice && ui.ctx().current_pass_index() == 0 {
            ui.ctx().request_discard("exercise the second pass");
        }
        let Model { range, curves, view, live, hold_range, follows, .. } = &mut *model;
        let selection = Selection::single(KeyframeId::new(1));
        let area = Rect::from_min_size(ui.max_rect().min, vec2(600.0, 180.0));
        let out = TimelineView::new("Timeline", Bind::bound(view), format(), secs(10.0))
            .show(ui, |ui, _| {
                GraphEditor::new("Graph", Bind::bound(range), curves, &selection)
                    .layout(layout)
                    .live(*live)
                    .hold_range(*hold_range)
                    .automation_key("graph")
                    .show_at(ui, area)
            })
            .inner;
        if let Some(out) = out {
            let mut seen = captured.borrow_mut();
            seen.range_events += out.range.events.len();
            if let Some(value) = out.keys_moved.as_ref().and_then(|event| event.value()) {
                seen.keys.push(*value);
            }
            if let Some(end @ (DragEvent::Commit(_) | DragEvent::Cancel)) = &out.keys_moved {
                seen.key_ends.push(matches!(end, DragEvent::Cancel));
            }
            if let Some(value) = out.handle_moved.as_ref().and_then(|event| event.value()) {
                seen.handles.push(*value);
                if *follows {
                    curves[0].keys[0].out_handle = Some((value.time, value.value));
                }
            }
            if let Some(key) = out.context {
                seen.contexts.push(key);
            }
            seen.held.push(out.context_held);
            if out.context_held.is_some() {
                Menu::context("Keyframe", &out.range.response).show(ui, |ui, _| {
                    MenuItem::new("Delete").show(ui);
                });
            }
        }
    });
    fixture.room(vec2(600.0, 200.0));
    fixture.settle();
    (fixture, model, seen)
}

fn target(fixture: &Fixture, suffix: &str) -> Target {
    let name = format!("Curve {}{}", format_time(secs(2.0), &format()), suffix);
    fixture.by_label(&name).unwrap_or_else(|| panic!("missing {name}"))
}

#[trial]
fn an_inline_key_drag_keeps_its_time_and_a_handle_drag_keeps_its_value() {
    for modifiers in [Modifiers::NONE, Modifiers::SHIFT] {
        let (mut fixture, model, seen) = graph(GraphLayout::Inline);
        model.borrow_mut().twice = true;
        fixture.hold(modifiers);
        let key = target(&fixture, "");
        // The key is keyed by the tail its host names.
        assert_eq!(fixture.tree().find_key("graph.keyframe.48.x"), vec![key.node]);
        fixture.drag(&key, vec2(80.0, -20.0));
        let value = *seen.borrow().keys.last().expect("key drag");
        assert_eq!(value.curve, model.borrow().curves[0].id);
        assert_eq!(value.delta_time, Tick::ZERO);
        assert_ne!(value.delta_value, 0.0);
    }
    let (mut fixture, model, seen) = graph(GraphLayout::Inline);
    let (grab_value, neighbour_time) = {
        let model = model.borrow();
        (model.curves[0].keys[0].out_handle.unwrap().1, model.curves[0].keys[1].time)
    };
    let handle = target(&fixture, " outgoing handle");
    fixture.drag(&handle, vec2(400.0, -40.0));
    let value = *seen.borrow().handles.last().expect("handle drag");
    assert_eq!(value.value, grab_value);
    assert_eq!(value.time, neighbour_time);
    assert_eq!(value.influence, 1.0);
    let (mut fixture, _, seen) = graph(GraphLayout::Inline);
    let handle = target(&fixture, " outgoing handle");
    fixture.drag(&handle, vec2(-100.0, 0.0));
    let value = *seen.borrow().handles.last().expect("handle drag");
    assert!(value.time > secs(2.0));
    assert!(value.time < secs(3.0));
    assert!((value.influence - 0.01).abs() < 1e-9);
    for layout in [GraphLayout::Full, GraphLayout::Inline] {
        let (mut fixture, model, seen) = graph(layout);
        model.borrow_mut().twice = true;
        let pos = target(&fixture, "").center();
        fixture.frame(vec![moved(pos)]);
        fixture.frame(vec![secondary(pos, true)]);
        fixture.frame(vec![secondary(pos, false)]);
        assert_eq!(seen.borrow().contexts.as_slice(), &[KeyframeId::new(1)]);
    }
}

/// A secondary click on a key reports it as held in every later pass while the menu hung from the editor stays open,
/// input or none, in both layouts; once Escape closes the menu no key is held.
#[trial]
fn a_keys_menu_is_held_each_pass_until_it_closes() {
    for layout in [GraphLayout::Full, GraphLayout::Inline] {
        let (mut fixture, _, seen) = graph(layout);
        let pos = target(&fixture, "").center();
        fixture.frame(vec![moved(pos)]);
        fixture.frame(vec![secondary(pos, true)]);
        fixture.frame(vec![secondary(pos, false)]);
        assert!(fixture.by_label("Delete").is_some(), "{layout:?}: the key's menu opened");
        seen.borrow_mut().held.clear();
        fixture.frame(Vec::new());
        fixture.frame(vec![moved(pos + vec2(5.0, 0.0))]);
        let held = std::mem::take(&mut seen.borrow_mut().held);
        assert!(!held.is_empty() && held.iter().all(|key| *key == Some(KeyframeId::new(1))), "{layout:?}: each pass names the key: {held:?}");
        fixture.key(Key::Escape, Modifiers::NONE);
        fixture.frame(Vec::new());
        assert!(fixture.by_label("Delete").is_none(), "{layout:?}: Escape closed the menu");
        seen.borrow_mut().held.clear();
        fixture.frame(Vec::new());
        assert!(seen.borrow().held.iter().all(Option::is_none), "{layout:?}: a closed menu holds no key");
    }
}

#[trial]
fn an_inline_range_widens_and_holds_while_shown() {
    let (mut fixture, model, seen) = graph(GraphLayout::Inline);
    {
        let mut model = model.borrow_mut();
        model.twice = true;
        model.curves[0].samples.push((secs(4.0), 250.0));
    }
    fixture.frame(Vec::new());
    assert_eq!(fixture.passes(), 2);
    let widened = model.borrow().range;
    assert!(widened.high > 250.0);
    let events = seen.borrow().range_events;
    assert!(events > 0);
    let key = target(&fixture, "");
    let changing = model.clone();
    fixture.drag_at_pausing(key.center(), vec2(20.0, -20.0), |fixture| {
        let before = target(fixture, "").center();
        changing.borrow_mut().curves[0].samples.pop();
        fixture.frame(Vec::new());
        assert_eq!(target(fixture, "").center(), before, "the plot does not move under a drag");
    });
    fixture.frame(Vec::new());
    assert_eq!(fixture.passes(), 2);
    assert_eq!(model.borrow().range, widened);
    assert_eq!(seen.borrow().range_events, events);
}

/// The readouts a frame painted: the numbers among its texts (an inline graph draws no value grid labels).
fn readouts(fixture: &Fixture) -> Vec<(Rect, f64)> {
    fixture.texts().iter().filter_map(|text| text.text.trim().parse::<f64>().ok().map(|value| (text.rect, value))).collect()
}

/// Under `GraphKeyDrag::Preview`, while a key drag is held, before the host takes the move, the dragged key stands
/// where the pointer has taken it and reads its new value beside it, above it and past it; once the drag ends the
/// readout goes (the host here keeps its curves, so the key is back where it was).
#[trial]
fn a_held_key_drag_shows_the_key_at_the_pointer_with_its_value() {
    let (mut fixture, model, _) = graph(GraphLayout::Inline);
    fixture.root_value(GraphKeyDrag::Preview);
    fixture.settle();
    let start = target(&fixture, "").center();
    let side = 16.0;
    let near = |bounds: &[Rect], at: egui::Pos2| bounds.iter().any(|b| b.width() <= side && b.center().distance(at) < 2.0);
    assert!(readouts(&fixture).is_empty(), "no readout at rest");
    let lift = vec2(0.0, -30.0);
    let at_rest_value = model.borrow().curves[0].keys[0].value;
    fixture.drag_at_pausing(start, lift, |fixture| {
        fixture.frame(Vec::new());
        let shown = readouts(fixture);
        assert_eq!(shown.len(), 1, "one readout while the drag is held: {shown:?}");
        let (rect, value) = shown[0];
        assert!(value > at_rest_value, "the readout is the raised value: {value} over {at_rest_value}");
        let held = start + lift;
        assert!(rect.left() > held.x && rect.bottom() < held.y, "the readout stands above and past the held key: {rect:?} at {held:?}");
        assert!(near(fixture.shape_bounds(), held), "the key is painted at the pointer");
    });
    fixture.frame(Vec::new());
    assert!(readouts(&fixture).is_empty(), "the readout goes with the drag");
}

/// By default (`GraphKeyDrag::Host`) a held key drag draws the keys where the host's curves put them and reads no
/// value: a host that applies each update would otherwise see its keys moved twice.
#[trial]
fn a_held_key_drag_leaves_the_keys_to_the_host_by_default() {
    let (mut fixture, _, _) = graph(GraphLayout::Inline);
    let start = target(&fixture, "").center();
    let side = 16.0;
    let near = |bounds: &[Rect], at: egui::Pos2| bounds.iter().any(|b| b.width() <= side && b.center().distance(at) < 2.0);
    let lift = vec2(0.0, -30.0);
    fixture.drag_at_pausing(start, lift, |fixture| {
        fixture.frame(Vec::new());
        assert!(readouts(fixture).is_empty(), "no readout while the drag is held");
        assert!(!near(fixture.shape_bounds(), start + lift), "no key is painted at the pointer");
    });
}

/// A flat curve (every key and sample at one value) shown at its own range (`auto_range`, as a host shows a graph the
/// first time) stands mid-graph, not on the plot's top or bottom edge.
#[trial]
fn a_flat_curve_stands_mid_graph() {
    let keys = [2.0, 4.0, 6.0].map(|at| GraphKey::new(KeyframeId::new(at as u64), secs(at), 100.0, KeyframeInterpolation::Linear));
    let curves = vec![GraphCurve::new(1, "Curve", vec![(secs(2.0), 100.0), (secs(6.0), 100.0)], keys.to_vec())];
    let (low, high) = craft_timeline::ui::auto_range(&curves, craft_timeline::ui::GraphMode::Value);
    let range = Rc::new(RefCell::new(GraphRange { low, high, ..GraphRange::default() }));
    let plot = Rc::new(RefCell::new(Rect::NOTHING));
    let (shown, placed) = (range.clone(), plot.clone());
    let mut view = TimeView::new(Tick::ZERO, 50.0);
    let mut fixture = Fixture::new(move |ui| {
        let area = Rect::from_min_size(ui.max_rect().min, vec2(600.0, 180.0));
        *placed.borrow_mut() = area;
        let selection = Selection::single(KeyframeId::new(1));
        let mut range = shown.borrow_mut();
        TimelineView::new("Timeline", Bind::bound(&mut view), format(), secs(10.0))
            .show(ui, |ui, _| GraphEditor::new("Graph", Bind::bound(&mut *range), &curves, &selection).layout(GraphLayout::Inline).show_at(ui, area));
    });
    fixture.room(vec2(600.0, 200.0));
    fixture.settle();
    let key = fixture.by_label(&format!("Curve {}", format_time(secs(4.0), &format()))).expect("the middle key");
    let area = *plot.borrow();
    let (from_top, from_bottom) = (key.center().y - area.top(), area.bottom() - key.center().y);
    assert!(from_top > 0.0 && from_bottom > 0.0, "the key lies inside the plot: {from_top} {from_bottom}");
    assert!(
        (from_top - from_bottom).abs() < area.height() / 4.0,
        "a flat curve stands mid-graph: {from_top} from the top, {from_bottom} from the bottom"
    );
}

/// [`graph`] inline and live. With [`Model::follows`] set, its host puts each update of a handle drag into the curves.
fn live_graph() -> (Fixture, Rc<RefCell<Model>>, Rc<RefCell<Seen>>) {
    let (mut fixture, model, seen) = graph(GraphLayout::Inline);
    model.borrow_mut().live = true;
    fixture.settle();
    (fixture, model, seen)
}

/// The value a second the outgoing handle of the first key points along.
fn slope(handle: &HandleMove) -> f64 {
    (handle.value - 30.0) / (handle.time - secs(2.0)).seconds()
}

/// Gives the first key a neighbour before it, half a point of value under it, for its incoming handle to end at.
fn add_key_before(model: &Rc<RefCell<Model>>) {
    model.borrow_mut().curves[0].keys.push(GraphKey::new(KeyframeId::new(3), secs(0.5), 29.5, KeyframeInterpolation::Linear));
}

/// A live graph's handle follows the pointer in time and in value. Past the neighbour it ends there and still points at
/// the pointer. The incoming handle does so towards the key before.
#[trial]
fn a_live_handle_moves_in_time_and_value_and_ends_at_its_neighbour() {
    for (suffix, by, inner, neighbour) in
        [(" outgoing handle", vec2(50.0, -30.0), secs(3.0), secs(6.0)), (" incoming handle", vec2(-10.0, -20.0), secs(1.0), secs(0.5))]
    {
        let drag = |reach: f32| {
            let (mut fixture, model, seen) = live_graph();
            add_key_before(&model);
            fixture.settle();
            let key = target(&fixture, "").center();
            let handle = target(&fixture, suffix);
            let to = key + reach * (handle.center() + by - key);
            fixture.drag(&handle, to - handle.center());
            *seen.borrow().handles.last().expect("handle drag")
        };
        let near = drag(1.0);
        assert!(near.time > inner.min(neighbour) && near.time < inner.max(neighbour) && near.value > 30.0, "{near:?}");
        let far = drag(3.0);
        assert_eq!((far.time, far.influence), (neighbour, 1.0));
        assert!((slope(&far) - slope(&near)).abs() < 1e-3 * slope(&near).abs(), "the same direction: {far:?} {near:?}");
    }
}

/// Once a live handle drag ends, by its release or by Escape, the range widens to the curve it left.
#[trial]
fn after_a_live_handle_drag_the_range_widens_to_the_curve() {
    for escape in [false, true] {
        let (mut fixture, model, _) = live_graph();
        let range = model.borrow().range;
        let at = target(&fixture, " outgoing handle").center();
        let changing = model.clone();
        fixture.drag_at_pausing(at, vec2(30.0, -20.0), |fixture| {
            changing.borrow_mut().curves[0].samples.insert(1, (secs(4.0), 900.0));
            fixture.frame(Vec::new());
            assert_eq!(changing.borrow().range, range, "the range keeps still during the drag");
            if escape {
                fixture.key(Key::Escape, Modifiers::NONE);
            }
        });
        fixture.frame(Vec::new());
        fixture.frame(Vec::new());
        assert!(model.borrow().range.high > 900.0, "escape: {escape}, {:?}", model.borrow().range);
    }
}

/// A live speed graph's handle has the pointer's value also past the neighbour, and a pointer that rests changes nothing.
#[trial]
fn a_level_handle_past_its_neighbour_stays_at_the_pointer() {
    let (mut fixture, model, seen) = live_graph();
    {
        let mut model = model.borrow_mut();
        (model.range.mode, model.follows) = (GraphMode::Speed, true);
    }
    fixture.settle();
    let at = target(&fixture, " outgoing handle").center();
    // the neighbour is 200 points from the key and the handle's rest 50
    fixture.drag_at_pausing(at, vec2(350.0, -30.0), |fixture| {
        let far = *seen.borrow().handles.last().expect("handle drag");
        assert_eq!((far.time, far.influence), (secs(6.0), 1.0));
        for _ in 0..3 {
            fixture.frame(Vec::new());
            assert_eq!(*seen.borrow().handles.last().expect("handle drag"), far, "the pointer rests");
        }
        let dot = target(fixture, " outgoing handle").center();
        assert!((dot.y - (at.y - 30.0)).abs() < 1.0, "the handle stands as high as the pointer: {dot:?}, grabbed at {at:?}");
    });
}

/// A live handle stays on its own side of its key, whether or not the curve has a key to end at there.
#[trial]
fn a_live_handle_never_crosses_its_key() {
    for (suffix, direction) in [(" outgoing handle", 1.0_f32), (" incoming handle", -1.0)] {
        for neighbour in [false, true] {
            let (mut fixture, model, seen) = live_graph();
            if !neighbour {
                model.borrow_mut().curves[0].keys.truncate(1);
            } else if direction < 0.0 {
                add_key_before(&model);
            }
            fixture.settle();
            let handle = target(&fixture, suffix);
            fixture.drag(&handle, vec2(-90.0 * direction, 0.0));
            let last = *seen.borrow().handles.last().expect("handle drag");
            let away = (last.time - secs(2.0)).seconds() * f64::from(direction);
            assert!(away > 0.0 && away < 0.1, "{suffix}, neighbour: {neighbour}, {last:?}");
        }
    }
}

/// A live handle shorter than a hundredth of its segment is held as it is when it is grabbed.
#[trial]
fn grabbing_a_short_live_handle_leaves_it_where_it_is() {
    let (mut fixture, model, seen) = live_graph();
    // half a point long at this zoom
    let short = (secs(2.01), 31.0);
    model.borrow_mut().curves[0].keys[0].out_handle = Some(short);
    fixture.settle();
    let at = target(&fixture, " outgoing handle").center();
    // the press moves far enough to start a drag and comes back
    fixture.drag_at_pausing(at, vec2(20.0, 0.0), |fixture| {
        fixture.frame(vec![moved(at)]);
        let last = *seen.borrow().handles.last().expect("handle drag");
        assert!((last.time - short.0).0.abs() <= 1 && (last.value - short.1).abs() < 1e-6, "{last:?}");
    });
}

const BOTH: Modifiers = Modifiers { alt: true, shift: true, ctrl: false, mac_cmd: false, command: false };

/// Alt breaks the pair and Shift asks for one line for as long as they are held, before the drag or during it: let go,
/// the drag goes on as it would without them. With both, the one pressed first says which handles move.
#[trial]
fn alt_and_shift_count_while_they_are_held_in_a_live_handle_drag() {
    let (none, alt, shift) = (Modifiers::NONE, Modifiers::ALT, Modifiers::SHIFT);
    let (free, alone, joined) = ((false, false), (true, false), (false, true));
    for steps in [
        vec![(alt, alone), (none, free), (shift, joined), (none, free)],
        vec![(alt, alone), (BOTH, alone), (alt, alone), (none, free)],
        vec![(shift, joined), (BOTH, joined), (shift, joined), (none, free)],
        vec![(alt, alone), (BOTH, alone), (shift, joined), (BOTH, joined), (alt, alone)],
        vec![(BOTH, alone)],
    ] {
        for before in [0, 1, 2] {
            let (mut fixture, _, seen) = live_graph();
            let at = target(&fixture, " outgoing handle").center();
            for (held, _) in steps.iter().take(before) {
                fixture.hold(*held);
                fixture.frame(vec![moved(at)]);
            }
            fixture.drag_at_pausing(at, vec2(30.0, -40.0), |fixture| {
                for (step, (held, asks)) in steps.iter().enumerate().skip(before.saturating_sub(1)) {
                    fixture.hold(*held);
                    fixture.frame(vec![moved(at + vec2(31.0, -41.0))]);
                    let last = *seen.borrow().handles.last().expect("handle drag");
                    assert_eq!((last.broken, last.rejoin), *asks, "step {step} of {steps:?}, {before} before the drag");
                    assert!(last.value > 30.0 && last.time > secs(3.0), "Shift holds no axis: {last:?}");
                }
            });
            let (last, asks) = (*seen.borrow().handles.last().expect("handle drag"), steps[steps.len() - 1].1);
            assert_eq!((last.broken, last.rejoin), asks, "the release keeps what the drag showed: {steps:?}");
            fixture.hold(none);
            fixture.frame(Vec::new());
            fixture.drag(&target(&fixture, " outgoing handle"), vec2(30.0, -20.0));
            let next = *seen.borrow().handles.last().expect("handle drag");
            assert_eq!((next.broken, next.rejoin), free, "the next drag starts without them");
        }
    }
}

/// The key and the button are let go at about the same time: a key up in the pass of the release takes nothing back.
#[trial]
fn a_key_let_go_with_the_button_still_counts() {
    let (mut fixture, _, seen) = live_graph();
    let at = target(&fixture, " outgoing handle").center();
    fixture.hold(Modifiers::ALT);
    fixture.drag_at_pausing(at, vec2(30.0, -40.0), |fixture| {
        fixture.hold(Modifiers::NONE);
    });
    assert!(seen.borrow().handles.last().expect("handle drag").broken);
}

/// Shift holds a handle level while the pointer is near its key's height, and lets it go past that. Alt pressed after it
/// takes the hold away, and pressed before it keeps it.
#[trial]
fn shift_holds_a_live_handle_level_until_it_is_pulled_away() {
    for (first, then, holds) in [
        (Modifiers::NONE, Modifiers::NONE, false),
        (Modifiers::SHIFT, Modifiers::SHIFT, true),
        (Modifiers::ALT, Modifiers::ALT, false),
        (Modifiers::ALT, BOTH, true),
        (Modifiers::SHIFT, BOTH, false),
    ] {
        let (mut fixture, _, seen) = live_graph();
        let at = target(&fixture, " outgoing handle").center();
        fixture.drag_at_pausing(at, vec2(30.0, -40.0), |fixture| {
            let mut value = |held, by: f32| {
                fixture.hold(held);
                fixture.frame(vec![moved(at + vec2(30.0, by))]);
                seen.borrow().handles.last().expect("handle drag").value
            };
            value(first, -40.0);
            for near in [-3.0, 3.0] {
                assert_eq!(value(then, near) == 30.0, holds, "{first:?} then {then:?}, {near} points off");
            }
            assert!(value(then, -40.0) > 30.0 && value(then, 40.0) < 30.0, "{first:?} then {then:?}: pulled away it follows");
        });
    }
}

/// The host of a live graph moves the key itself: the key stands at the pointer, not twice as far, and reads its value.
/// The range keeps still until the drag ends, however far the curve goes.
#[trial]
fn a_live_key_drag_follows_the_host_and_holds_the_range() {
    let (mut fixture, model, seen) = live_graph();
    fixture.root_value(GraphKeyDrag::Preview);
    fixture.settle();
    let start = target(&fixture, "").center();
    let range = model.borrow().range;
    let lift = vec2(0.0, -30.0);
    let changing = model.clone();
    fixture.drag_at_pausing(start, lift, |fixture| {
        let moved = seen.borrow().keys.last().expect("key drag").delta_value;
        assert!(moved > 0.0);
        let raised = 30.0 + moved;
        {
            let curve = &mut changing.borrow_mut().curves[0];
            curve.keys[0].value = raised;
            curve.samples = vec![(secs(2.0), raised), (secs(4.0), 900.0), (secs(6.0), 70.0)];
        }
        fixture.frame(Vec::new());
        let at = target(fixture, "").center();
        assert!(at.distance(start + lift) < 1.0, "the key stands at the pointer: {at:?}, not {:?}", start + lift);
        assert_eq!(readouts(fixture).len(), 1, "and reads its value");
        let drawn = |at: egui::Pos2| fixture.shape_bounds().iter().any(|b| b.width() <= 16.0 && b.center().distance(at) < 2.0);
        assert!(drawn(start + lift) && !drawn(start + 2.0 * lift), "it is painted there, not moved a second time");
        assert_eq!(changing.borrow().range, range, "the range keeps still");
    });
    fixture.frame(Vec::new());
    fixture.frame(Vec::new());
    assert!(model.borrow().range.high > 900.0, "after the drag it shows the whole curve");
}

/// A live host moves the key, so a drag can take it out of the plot. The drag goes on, and still ends by its release or
/// by Escape.
#[trial]
fn a_live_key_drag_that_leaves_the_plot_still_ends() {
    for escape in [false, true] {
        let (mut fixture, model, seen) = live_graph();
        let start = target(&fixture, "").center();
        let (changing, captured) = (model.clone(), seen.clone());
        fixture.drag_at_pausing(start, vec2(0.0, -300.0), |fixture| {
            let moved = captured.borrow().keys.last().expect("key drag").delta_value;
            changing.borrow_mut().curves[0].keys[0].value = 30.0 + moved;
            fixture.frame(Vec::new());
            fixture.frame(vec![self::moved(start + vec2(0.0, -320.0))]);
            assert!(captured.borrow().keys.last().expect("key drag").delta_value > moved, "the drag goes on");
            if escape {
                fixture.key(Key::Escape, Modifiers::NONE);
            }
        });
        fixture.frame(Vec::new());
        assert_eq!(seen.borrow().key_ends, [escape]);
    }
}

/// A neighbour at the far end of time does not overflow the handle's segment.
#[trial]
fn a_handle_drag_takes_a_neighbour_at_the_end_of_time() {
    for live in [false, true] {
        let (mut fixture, model, seen) = graph(GraphLayout::Inline);
        {
            let mut model = model.borrow_mut();
            model.live = live;
            model.curves[0].keys.push(GraphKey::new(KeyframeId::new(3), Tick(i64::MIN), 30.0, KeyframeInterpolation::Linear));
        }
        fixture.settle();
        let handle = target(&fixture, " incoming handle");
        fixture.drag(&handle, vec2(-10.0, 0.0));
        let last = *seen.borrow().handles.last().expect("handle drag");
        assert!(last.time < secs(2.0) && last.influence <= 1.0, "live: {live}, {last:?}");
    }
}

/// A graph whose range is held shows it as it is while its curves change, and widens once it is let go.
#[trial]
fn a_held_range_does_not_follow_the_curves() {
    let (mut fixture, model, _) = graph(GraphLayout::Inline);
    let before = target(&fixture, "").center();
    let range = model.borrow().range;
    {
        let mut model = model.borrow_mut();
        model.hold_range = true;
        model.curves[0].samples.push((secs(4.0), 900.0));
    }
    fixture.frame(Vec::new());
    assert_eq!((target(&fixture, "").center(), model.borrow().range), (before, range));
    model.borrow_mut().hold_range = false;
    fixture.frame(Vec::new());
    fixture.frame(Vec::new());
    assert!(model.borrow().range.high > 900.0);
}

/// Without `live` a handle drag is what it was: Alt counts as it was at the grab, Shift keeps to one axis, and no pair is
/// asked back into line. With it, Shift holds no axis and asks for one line.
#[trial]
fn only_a_live_graph_follows_alt_and_shift_during_a_handle_drag() {
    for live in [false, true] {
        let (mut fixture, model, seen) = graph(GraphLayout::Full);
        model.borrow_mut().live = live;
        fixture.settle();
        let at = target(&fixture, " outgoing handle").center();
        fixture.hold(Modifiers::ALT);
        fixture.drag_at_pausing(at, vec2(40.0, -20.0), |fixture| {
            fixture.hold(Modifiers::SHIFT);
            fixture.frame(vec![moved(at + vec2(41.0, -20.0))]);
        });
        let last = *seen.borrow().handles.last().expect("handle drag");
        assert_eq!((last.broken, last.rejoin), (!live, live), "live: {live}, {last:?}");
        assert!(last.time > secs(3.0), "{last:?}");
        assert_eq!(last.value > 30.0, live, "Shift holds the value without live only: {last:?}");
    }
}

#[trial]
fn animation_toggle_exposes_its_automation_key() {
    let mut fixture = Fixture::new(|ui| {
        craft_timeline::ui::AnimationToggle::new(Bind::given(true)).automation_key("animation").show(ui);
    });
    fixture.settle();
    assert_eq!(fixture.tree().find_key("animation").len(), 1);
}

/// An inspector's rows, each a field with its keyframe navigator pinned to the row's end (`Field::trailing`), lay out
/// once: a frame after they settled runs one pass, so a playing inspector is not laid out twice per frame.
#[trial]
fn fields_with_trailing_navigators_settle_to_one_pass() {
    use craft_ui::form::{Field, FieldGroup};
    use craft_ui::layout_components::{Row, Stack};
    use craft_ui::text::{FieldLook, NumberField, NumberFit};
    let mut fixture = Fixture::new(|ui| {
        Stack::new().scroll(craft_ui::contract::Scroll::vertical()).show(ui, |ui, _| {
            FieldGroup::new("Properties").labels(craft_ui::contract::LabelScheme::Inspector).show(ui, |ui, _| {
                for (label, animated) in [("Position", true), ("Scale", false), ("Opacity", true)] {
                    Field::new(label)
                        .trailing(move |ui, _| {
                            let _ = craft_timeline::ui::KeyframeNavigator::new(label, true, false, false).animated(animated).show(ui);
                        })
                        .show(ui, |ui, _| {
                            Row::new().show(ui, |ui, _| {
                                let mut value = Some(12.0);
                                NumberField::new(label, Bind::bound(&mut value)).look(FieldLook::Inline).fit(NumberFit::Value).show(ui);
                            });
                        });
                }
            });
        });
    });
    fixture.settle();
    for _ in 0..3 {
        fixture.frame(Vec::new());
        assert_eq!(fixture.passes(), 1, "a settled inspector lays its rows out in one pass");
    }
}

#[trial]
fn two_navigators_name_their_buttons_by_their_property() {
    let mut fixture = Fixture::new(|ui| {
        let _ = craft_timeline::ui::KeyframeNavigator::new("Opacity", true, true, false).automation_key("opacity").show(ui);
        let _ = craft_timeline::ui::KeyframeNavigator::new("Scale", true, true, false).automation_key("scale").show(ui);
    });
    fixture.settle();
    for part in ["prevKeyframe", "addKeyframe", "nextKeyframe"] {
        let names: Vec<String> = ["opacity", "scale"]
            .iter()
            .map(|owner| {
                let nodes = fixture.tree().find_key(&format!("{owner}.{part}"));
                assert_eq!(nodes.len(), 1, "{owner}.{part}");
                fixture.tree().name_of(nodes[0]).unwrap_or_default().to_owned()
            })
            .collect();
        assert!(names[0].contains("Opacity") && names[1].contains("Scale"), "each {part} names its property: {names:?}");
    }
}
