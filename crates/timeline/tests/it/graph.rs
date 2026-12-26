//! Interaction and range retention in inline graphs.

use std::cell::RefCell;
use std::rc::Rc;

use craft_behavior::{Mixed, PartKey, Selection};
use craft_timeline::ui::{
    GraphCurve, GraphEditor, GraphKey, GraphKeyDrag, GraphKeyMove, GraphLayout, GraphMode, GraphRange, GraphResize, GraphScale, HandleMove,
    KeyframeId, KeyframeInterpolation, TimelineView,
};
use craft_timeline::{FrameRate, Tick, TimeFormat, TimeView, format_time};
use craft_ui::contract::{Bind, Props as _, Show as _, ShowContainer as _};
use craft_ui::menu::{Menu, MenuItem};
use craft_ui::testing::focus::AccessActionKind;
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
}

struct Model {
    range: GraphRange,
    curves: Vec<GraphCurve>,
    view: TimeView,
    twice: bool,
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
    }));
    let seen = Rc::new(RefCell::new(Seen::default()));
    let (shown, captured) = (model.clone(), seen.clone());
    let mut fixture = Fixture::new(move |ui| {
        let mut model = shown.borrow_mut();
        if model.twice && ui.ctx().current_pass_index() == 0 {
            ui.ctx().request_discard("exercise the second pass");
        }
        let Model { range, curves, view, .. } = &mut *model;
        let selection = Selection::single(KeyframeId::new(1));
        let area = Rect::from_min_size(ui.max_rect().min, vec2(600.0, 180.0));
        let out = TimelineView::new("Timeline", Bind::bound(view), format(), secs(10.0))
            .show(ui, |ui, _| {
                GraphEditor::new("Graph", Bind::bound(range), curves, &selection).layout(layout).automation_key("graph").show_at(ui, area)
            })
            .inner;
        if let Some(out) = out {
            let mut seen = captured.borrow_mut();
            seen.range_events += out.range.events.len();
            if let Some(value) = out.keys_moved.as_ref().and_then(|event| event.value()) {
                seen.keys.push(*value);
            }
            if let Some(value) = out.handle_moved.as_ref().and_then(|event| event.value()) {
                seen.handles.push(*value);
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

/// The heights a graph with a grip under it shows: the one its host binds, and those of the graph, of its scale and of
/// a graph without a height.
#[derive(Default)]
struct Heights {
    bound: f32,
    graph: f32,
    scale: f32,
    standard: f32,
    /// The last height the grip reported as done, which a host saves.
    saved: f32,
}

/// The grip under a graph makes it, and the scale beside it, taller and shorter by a drag and by the arrow keys. Each
/// drag starts from the height the graph has, and the height stays between a short plot and six standard ones.
/// Assistive technology reads that height and sets it.
#[trial]
fn the_grip_under_a_graph_changes_its_height() {
    let seen = Rc::new(RefCell::new(Heights::default()));
    let shown = seen.clone();
    let mut view = TimeView::new(Tick::ZERO, 50.0);
    let mut fixture = Fixture::new(move |ui| {
        if ui.ctx().current_pass_index() == 0 {
            ui.ctx().request_discard("a drag counts once however often a frame is laid out");
        }
        let selection = Selection::single(KeyframeId::new(1));
        let mut range = GraphRange::default();
        let mut seen = shown.borrow_mut();
        // Nothing stored yet: the standard height.
        if seen.bound == 0.0 {
            seen.bound = GraphResize::height(ui, GraphMode::Value, seen.bound);
        }
        TimelineView::new("Timeline", Bind::bound(&mut view), format(), secs(10.0)).show(ui, |ui, _| {
            let standard = GraphEditor::new("Standard graph", Bind::given(GraphRange::default()), &[], &selection).layout(GraphLayout::Inline);
            seen.standard = standard.show(ui).range.response.rect.height();
            seen.scale = GraphScale::new("Value", GraphMode::Value, "1").plot_height(seen.bound).show(ui).rect.height();
            let graph = GraphEditor::new("Graph", Bind::bound(&mut range), &[], &selection).layout(GraphLayout::Inline);
            seen.graph = graph.plot_height(seen.bound).show(ui).range.response.rect.height();
            let done = GraphResize::new("Graph Height", Bind::bound(&mut seen.bound)).show(ui).events.committed().copied();
            seen.saved = done.unwrap_or(seen.saved);
        });
    });
    fixture.room(vec2(600.0, 1400.0));
    fixture.settle();
    let height = || seen.borrow().bound;
    let drag = |fixture: &mut Fixture, by: f32| {
        let grip = fixture.by_label("Graph Height").expect("the grip");
        fixture.drag(&grip, vec2(0.0, by));
        fixture.settle();
    };
    let standard = seen.borrow().standard;
    assert!((height() - standard).abs() < 0.5, "nothing stored is the standard height");
    let grip = fixture.by_label("Graph Height").expect("the grip");
    let told = fixture.tree().numeric_of(grip.node).and_then(|numeric| numeric.value);
    assert_eq!(told, Some(f64::from(height())), "the grip's value is the height, not where it lies");
    for by in [60.0, 20.0] {
        let from = height();
        drag(&mut fixture, by);
        assert!((height() - from - by).abs() < 1.5, "taller by the drag: {from} to {}", height());
        let seen = seen.borrow();
        assert!((seen.graph - seen.bound).abs() < 0.5, "the graph is as tall as it says");
        assert!((seen.scale - seen.graph).abs() < 0.5, "and its scale as tall as the graph");
        assert_eq!(seen.saved, seen.bound, "the host hears the height to save");
    }
    let from = height();
    let grip = fixture.by_label("Graph Height").expect("the grip").center();
    fixture.drag_at_pausing(grip, vec2(0.0, 40.0), |fixture| {
        fixture.key(Key::Escape, Modifiers::NONE);
    });
    fixture.settle();
    assert!((height() - from).abs() < 0.5, "Escape puts the height back: {}", height());
    assert_eq!(seen.borrow().saved, from, "and there is nothing new to save");
    drag(&mut fixture, 30.0);
    assert!((height() - from - 30.0).abs() < 1.5, "the drag after it starts afresh: {}", height());
    let from = height();
    let grip = fixture.by_label("Graph Height").expect("the grip").center();
    fixture.drag_hold_at(grip, vec2(0.0, 40.0)).release_at(grip + vec2(0.0, 55.0));
    fixture.settle();
    assert!((height() - from - 55.0).abs() < 1.5, "the height where the button came up: {from} to {}", height());
    assert_eq!(seen.borrow().saved, height(), "which the host hears");
    for _ in 0..8 {
        fixture.key(Key::Tab, Modifiers::NONE);
        if fixture.focused_stop().and_then(|(_, part)| part).is_some_and(|part| part.key == PartKey::new("grip")) {
            break;
        }
    }
    let from = height();
    fixture.key(Key::ArrowDown, Modifiers::NONE);
    fixture.settle();
    assert!(height() > from, "the down arrow makes it taller");
    assert_eq!(seen.borrow().saved, height(), "which the host hears too");
    fixture.key(Key::ArrowUp, Modifiers::NONE);
    fixture.settle();
    assert!((height() - from).abs() < 0.5, "and the up arrow shorter");
    let asked = standard * 1.5;
    let grip = fixture.by_label("Graph Height").expect("the grip");
    fixture.access(AccessActionKind::SetValue(f64::from(asked)), &grip).settle();
    assert_eq!(height(), asked, "a screen reader sets the height");
    assert_eq!(seen.borrow().saved, asked, "which the host hears too");
    let grip = fixture.by_label("Graph Height").expect("the grip");
    fixture.access(AccessActionKind::SetValue(1e9), &grip).settle();
    assert!(height() > asked && height() <= standard * 6.0 + 0.5, "a set height stays in range: {}", height());
    drag(&mut fixture, -800.0);
    assert!(height() > 0.0 && height() < standard, "no shorter than a short plot: {}", height());
    drag(&mut fixture, 1300.0);
    assert!(height() > standard * 2.0 && height() <= standard * 6.0 + 0.5, "no taller than six standard plots: {}", height());
}

/// A host's stored height is kept inside the grip's range, and one that is none shows the mode's standard height.
#[trial]
fn a_stored_graph_height_is_kept_in_range() {
    let mut fixture = Fixture::new(|ui| {
        let height = |mode, stored| GraphResize::height(ui, mode, stored);
        let value = height(GraphMode::Value, 0.0);
        let speed = height(GraphMode::Speed, 0.0);
        assert!(speed < value, "a speed graph is the short one");
        for none in [-5.0, f32::NAN, f32::INFINITY] {
            assert_eq!(height(GraphMode::Value, none), value);
        }
        assert_eq!(height(GraphMode::Value, 1.0), speed, "no shorter than a short plot");
        assert!(height(GraphMode::Value, 1e9) < 1e9);
        let between = (speed + value) / 2.0;
        assert_eq!(height(GraphMode::Speed, between), between);
    });
    fixture.settle();
}

/// A grip for graphs of several heights shows none: it draws nothing and a drag on it changes nothing.
#[trial]
fn a_grip_with_a_mixed_height_draws_nothing() {
    let shown = Rc::new(RefCell::new(Mixed::Mixed));
    let bound = shown.clone();
    let mut fixture = Fixture::new(move |ui| {
        GraphResize::new("Graph Height", Bind::bound_mixed(&mut bound.borrow_mut())).show(ui);
    });
    fixture.settle();
    let middle = fixture.shown().center();
    fixture.drag_at(middle, vec2(0.0, 40.0)).settle();
    assert_eq!(*shown.borrow(), Mixed::<f32>::Mixed);
}
