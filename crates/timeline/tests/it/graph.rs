//! Interaction and range retention in inline graphs.

use std::cell::RefCell;
use std::rc::Rc;

use craft_behavior::Selection;
use craft_timeline::ui::{
    GraphCurve, GraphEditor, GraphKey, GraphKeyDrag, GraphKeyMove, GraphLayout, GraphRange, HandleMove, KeyframeId, KeyframeInterpolation,
    TimelineView,
};
use craft_timeline::{FrameRate, Tick, TimeFormat, TimeView, format_time};
use craft_ui::contract::{Bind, Props as _, Show as _, ShowContainer as _};
use craft_ui::menu::{Menu, MenuItem};
use craft_ui::testing::input::key_press;
use craft_ui::testing::pointer::{moved, press, release, secondary};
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

/// An arrow key moves the selected keys, but a drag of a key or a handle stays the pointer's until it has ended: arrows
/// pressed in its first pass, while it is held and in its last pass change nothing the graph reports.
#[trial]
fn an_arrow_key_waits_for_the_end_of_a_drag() {
    let arrow = || key_press(Key::ArrowUp, Modifiers::NONE);
    for (part, by) in [("", vec2(0.0, -20.0)), (" outgoing handle", vec2(20.0, 0.0))] {
        let dragged = |arrows: bool| {
            let (mut fixture, _, seen) = graph(GraphLayout::Inline);
            let from = target(&fixture, part).center();
            let with_arrow = |event| if arrows { vec![event, arrow()] } else { vec![event] };
            fixture.frame(vec![moved(from)]);
            fixture.frame(vec![press(from)]);
            fixture.frame(with_arrow(moved(from + by)));
            fixture.frame(with_arrow(moved(from + by)));
            fixture.frame(with_arrow(release(from + by)));
            fixture.frame(Vec::new());
            (fixture, seen)
        };
        let report = |seen: &Seen| (seen.keys.clone(), seen.handles.clone());
        let alone = report(&dragged(false).1.borrow());
        let (mut fixture, seen) = dragged(true);
        assert_eq!(report(&seen.borrow()), alone, "{part:?}: the drag is reported as without the arrows");
        let before = seen.borrow().keys.len();
        fixture.key(Key::ArrowUp, Modifiers::NONE);
        assert_eq!(seen.borrow().keys.len(), before + 1, "{part:?}: after the drag an arrow moves the keys again");
    }
}

/// An app may take the dragged key or handle away during its drag, which can then report no commit and no cancel. The drag
/// is still over with the button, so the arrows work again once the key is back.
#[trial]
fn a_drag_whose_part_goes_away_ends_with_the_button() {
    for (part, by) in [("", vec2(0.0, -20.0)), (" outgoing handle", vec2(20.0, 0.0))] {
        let (mut fixture, model, seen) = graph(GraphLayout::Inline);
        let from = target(&fixture, part).center();
        fixture.frame(vec![moved(from)]);
        fixture.frame(vec![press(from)]);
        fixture.frame(vec![moved(from + by)]);
        fixture.frame(vec![moved(from + by)]);
        assert!(!seen.borrow().keys.is_empty() || !seen.borrow().handles.is_empty(), "{part:?}: the drag runs");
        let keys = std::mem::take(&mut model.borrow_mut().curves[0].keys);
        fixture.frame(Vec::new());
        fixture.frame(vec![release(from + by)]);
        fixture.frame(Vec::new());
        model.borrow_mut().curves[0].keys = keys;
        fixture.frame(Vec::new());
        let before = seen.borrow().keys.len();
        fixture.key(Key::ArrowUp, Modifiers::NONE);
        assert_eq!(seen.borrow().keys.len(), before + 1, "{part:?}: an arrow moves the keys again");
    }
}

#[trial]
fn after_a_handle_drag_the_plot_follows_the_curves_again() {
    let (mut fixture, model, _) = graph(GraphLayout::Inline);
    let handle = target(&fixture, " outgoing handle");
    fixture.drag(&handle, vec2(20.0, 0.0));
    let before = target(&fixture, "").center();
    model.borrow_mut().curves[0].samples.push((secs(4.0), 250.0));
    fixture.frame(Vec::new());
    fixture.frame(Vec::new());
    let key = target(&fixture, "").center();
    assert_ne!(key, before, "the range widened, so the key stands elsewhere");
    let painted = fixture.shape_bounds().iter().any(|shape| shape.width() <= 16.0 && shape.center().distance(key) < 2.0);
    assert!(painted, "the key is painted where the pointer finds it: {key:?}");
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
