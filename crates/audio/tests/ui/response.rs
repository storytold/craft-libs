//! Trials of the response plot and its nodes.

use std::cell::{Cell, RefCell};
use std::collections::HashSet;
use std::rc::Rc;

use craft_audio::ui::response::{PlotAxis, PlotCurve, PlotInk, PlotNode, ResponsePlot, ResponsePlotStyle};
use craft_behavior::{EditEvent, Mixed};
use craft_ui::contract::{Bind, Props as _, Show as _};
use craft_ui::style::Adjust;
use craft_ui::testing::{Fixture, Target, pointer, trial};
use egui::{Key, Modifiers, Shape, vec2};

type Point = [Mixed<f64>; 2];

/// What one node's point and width edits reported, in order.
type PointAndWidthEdits = (Vec<EditEvent<Point>>, Vec<EditEvent<f64>>);

/// The two nodes of the drag trial: a peak that moves freely and a high pass that keeps its level.
const PEAK: [f64; 2] = [1_000.0, 0.0];
const HIGH_PASS: [f64; 2] = [100.0, 12.0];

/// What a plot with two nodes held and reported.
struct Rig {
    values: Rc<Cell<[Point; 2]>>,
    /// The events each node reported since the last clear.
    events: Rc<RefCell<[Vec<EditEvent<Point>>; 2]>>,
    /// The wheel notches and the double clicks each node reported since the start.
    wheel: Rc<Cell<[i32; 2]>>,
    toggles: Rc<Cell<[u32; 2]>>,
    fixture: Fixture,
}

impl Rig {
    fn new() -> Self {
        let values = Rc::new(Cell::new([Mixed::each(PEAK), Mixed::each(HIGH_PASS)]));
        let events: Rc<RefCell<[Vec<EditEvent<Point>>; 2]>> = Rc::default();
        let wheel = Rc::new(Cell::new([0; 2]));
        let toggles = Rc::new(Cell::new([0; 2]));
        let (held, seen, turned, toggled) = (values.clone(), events.clone(), wheel.clone(), toggles.clone());
        let mut fixture = Fixture::new(move |ui| {
            let mut now = held.get();
            let [peak, high_pass] = &mut now;
            let shown = ResponsePlot::new("Equaliser", PlotAxis::LogFrequency, -30.0..=30.0)
                .nodes(vec![
                    PlotNode::new("peak", "Peak", Bind::bound(peak)).automation_key("eq.node.peak"),
                    PlotNode::new("high-pass", "High pass", Bind::bound(high_pass)).fixed_y(),
                ])
                .show(ui);
            for (i, node) in shown.nodes.iter().enumerate() {
                seen.borrow_mut()[i].extend(node.edit.events.iter().cloned());
                let mut notches = turned.get();
                notches[i] += node.wheel;
                turned.set(notches);
                let mut doubles = toggled.get();
                doubles[i] += u32::from(node.toggled);
                toggled.set(doubles);
            }
            held.set(now);
        });
        fixture.room(vec2(700.0, 400.0));
        fixture.settle();
        Rig { values, events, wheel, toggles, fixture }
    }

    /// The node named `name`, where it stands now.
    fn node(&self, name: &str) -> Target {
        self.fixture.by_label(name).unwrap_or_else(|| panic!("the node {name} is in the tree"))
    }

    /// The frequency and level of node `i`.
    fn value(&self, i: usize) -> (f64, f64) {
        let value = self.values.get()[i];
        (*value[0].same().expect("a frequency"), *value[1].same().expect("a level"))
    }

    fn clear_events(&self) {
        *self.events.borrow_mut() = Default::default();
    }
}

fn near(a: f64, b: f64, tolerance: f64) -> bool {
    (a - b).abs() <= tolerance * a.abs().max(b.abs()).max(1e-9)
}

/// The label and ring follow the same value in every frame of a held drag.
#[trial]
fn a_drag_paints_the_node_label_and_ring_at_the_same_value() {
    let mut rig = Rig::new();
    let from = rig.node("Peak").center();
    rig.fixture.frame(vec![pointer::moved(from)]);
    rig.fixture.frame(vec![pointer::press(from)]);
    let mut offset = None;
    for by in [vec2(15.0, -10.0), vec2(45.0, -20.0), vec2(70.0, -35.0)] {
        let at = from + by;
        let shapes = rig.fixture.frame_shapes_with(vec![pointer::moved(at)]);
        let text = shapes
            .iter()
            .find_map(|shape| match shape {
                Shape::Text(text) if text.galley.text() == "Peak" => Some(text.pos),
                _ => None,
            })
            .expect("the node label is painted");
        let ring = shapes
            .iter()
            .filter_map(|shape| match shape {
                Shape::Circle(circle) => Some(circle.center),
                _ => None,
            })
            .min_by(|a, b| a.distance_sq(at).total_cmp(&b.distance_sq(at)))
            .expect("the node ring is painted");
        assert!(ring.distance(at) < by.length(), "the ring follows the drag");
        let relative = text - ring;
        if let Some(first) = offset {
            assert!((relative - first).length() < 1.0, "label and ring keep their relative position: {first:?} and {relative:?}");
        } else {
            offset = Some(relative);
        }
    }
    rig.fixture.frame(vec![pointer::release(from + vec2(70.0, -35.0))]);
}

/// A node is a part of its plot: the pointer over it shows the plot's hint, as over the curve (an equaliser's bands).
#[trial]
fn the_pointer_over_a_node_shows_its_plots_hint() {
    const HINT: &str = "Drag a band to set its frequency and gain";
    let seen = Rc::new(RefCell::new(None));
    let hovered = Rc::clone(&seen);
    let mut fixture = Fixture::new(move |ui| {
        let mut peak = Mixed::each(PEAK);
        ResponsePlot::new("Equaliser", PlotAxis::LogFrequency, -30.0..=30.0)
            .tooltip(HINT)
            .nodes(vec![PlotNode::new("peak", "Peak", Bind::bound(&mut peak))])
            .show(ui);
        *hovered.borrow_mut() = craft_ui::contract::tooltip::hovered_hint(ui.ctx());
    });
    fixture.room(vec2(700.0, 400.0)).settle();
    let node = fixture.by_label("Peak").expect("the node is in the tree").center();
    fixture.frame(vec![pointer::moved(node)]).idle(1);
    assert_eq!(seen.borrow().as_deref(), Some(HINT), "the node shows the plot's hint");
}

/// An editor's plot takes the app's `size.plot.editor` and a preview plot keeps `size.plot.height`: an app that sets the
/// editor height taller shows its parametric equaliser taller than its graphic one; one that sets neither shows both
/// alike.
#[trial]
fn an_editor_plot_takes_the_editor_height_and_a_preview_keeps_the_plot_height() {
    use craft_audio::ui::response::PlotKind;
    use craft_ui::runtime::env::RootEnv;
    use std::sync::Arc;
    let height = |kind: PlotKind, sizes: &[u8]| {
        let mut fixture = Fixture::new(move |ui| {
            ResponsePlot::new("Response", PlotAxis::LogFrequency, -30.0..=30.0).kind(kind).show(ui);
        });
        let mut root = RootEnv::default();
        root.sizes = Arc::new(craft_theme::AppSizes::parse(sizes).expect("the sizes parse"));
        fixture.root(root).room(vec2(640.0, 600.0)).settle();
        fixture.by_label("Response").expect("the plot shows").rect.height()
    };
    let tall = br#"{"all":{"size.plot.editor":320}}"#;
    assert!(height(PlotKind::Editor, tall) > height(PlotKind::Standard, tall), "the editor's plot stands taller than a preview");
    let plain = br#"{"all":{}}"#;
    assert_eq!(height(PlotKind::Editor, plain), height(PlotKind::Standard, plain), "an app that sets neither keeps both alike");
}

/// A node's name stands inside its ring, centred on it, so close nodes never crowd each other's names.
#[trial]
fn a_node_name_is_centred_in_its_ring() {
    let mut rig = Rig::new();
    let at = rig.node("Peak").center();
    let shapes = rig.fixture.frame_shapes_with(vec![]);
    let name = shapes
        .iter()
        .find_map(|shape| match shape {
            Shape::Text(text) if text.galley.text() == "Peak" => Some(text.pos + text.galley.size() / 2.0),
            _ => None,
        })
        .expect("the node's name is painted");
    let ring = shapes
        .iter()
        .filter_map(|shape| match shape {
            Shape::Circle(circle) => Some(circle.center),
            _ => None,
        })
        .min_by(|a, b| a.distance_sq(at).total_cmp(&b.distance_sq(at)))
        .expect("the node's ring is painted");
    assert!(name.distance(ring) < 1.0, "the name is centred on its ring: name {name:?}, ring {ring:?}");
}

/// Equal distances along a log axis are equal frequency ratios, the level follows the pointer on a linear axis, a
/// node that keeps its level keeps it, Escape restores the value, and one drag is one gesture. A node is found by the
/// key its host gives it.
#[trial]
fn a_node_drag_on_a_log_axis_reports_frequency_and_db_in_one_gesture() {
    let mut rig = Rig::new();
    let start = rig.value(0);
    assert_eq!(start, (PEAK[0], PEAK[1]), "the plot shows the value it was given");
    // The node carries the whole key its host names, with no plot key before it.
    assert_eq!(rig.fixture.tree().find_key("eq.node.peak"), vec![rig.node("Peak").node]);

    // Two equal drags to the right: each multiplies the frequency by the same ratio.
    rig.clear_events();
    let node = rig.node("Peak");
    rig.fixture.drag(&node, vec2(40.0, 0.0));
    let first = rig.value(0);
    let node = rig.node("Peak");
    rig.fixture.drag(&node, vec2(40.0, 0.0));
    let second = rig.value(0);
    assert!(first.0 > start.0, "a drag to the right raises the frequency");
    assert!(near(first.0 / start.0, second.0 / first.0, 1e-3), "equal distances are equal ratios: {start:?} {first:?} {second:?}");
    assert!(near(first.1, start.1, 1e-6) && near(second.1, start.1, 1e-6), "a drag along x leaves the level");

    // Two equal drags upward: each adds the same number of decibels.
    let node = rig.node("Peak");
    rig.fixture.drag(&node, vec2(0.0, -20.0));
    let up = rig.value(0);
    let node = rig.node("Peak");
    rig.fixture.drag(&node, vec2(0.0, -20.0));
    let higher = rig.value(0);
    assert!(up.1 > second.1, "a drag up raises the level");
    assert!(near(up.1 - second.1, higher.1 - up.1, 1e-3), "equal distances are equal decibels");
    assert!(near(up.0, second.0, 1e-6), "a drag along y leaves the frequency");

    // Each drag is one gesture: one begin, one commit, one id.
    let events = rig.events.borrow()[0].clone();
    let begins = events.iter().filter(|event| matches!(event, EditEvent::Begin { .. })).count();
    let commits = events.iter().filter(|event| matches!(event, EditEvent::Commit { .. })).count();
    assert_eq!((begins, commits), (4, 4), "four drags, each begun and committed once");
    rig.clear_events();
    let node = rig.node("Peak");
    rig.fixture.drag(&node, vec2(-30.0, 15.0));
    let ids: HashSet<_> = rig.events.borrow()[0].iter().filter_map(EditEvent::id).collect();
    assert_eq!(ids.len(), 1, "one drag is one gesture");

    // A node that keeps its level moves along x only.
    let high_pass = rig.value(1);
    let node = rig.node("High pass");
    rig.fixture.drag(&node, vec2(30.0, -30.0));
    let moved = rig.value(1);
    assert!(moved.0 > high_pass.0, "the high pass follows the pointer along x");
    assert_eq!(moved.1, high_pass.1, "the high pass keeps its level");

    // Escape during a drag puts the value back, with a cancel and no commit.
    let before = rig.value(0);
    rig.clear_events();
    let node = rig.node("Peak");
    let from = node.center();
    rig.fixture.drag_hold_at(from, vec2(40.0, -20.0));
    assert!(rig.value(0).0 != before.0, "the value follows the held drag");
    rig.fixture.key(Key::Escape, Modifiers::NONE);
    rig.fixture.release_at(from + vec2(40.0, -20.0));
    assert_eq!(rig.value(0), before, "Escape restores the value");
    let events = rig.events.borrow()[0].clone();
    assert!(events.iter().any(|event| matches!(event, EditEvent::Cancel { .. })), "Escape cancels the gesture");
    assert!(!events.iter().any(|event| matches!(event, EditEvent::Commit { .. })), "a cancelled drag commits nothing");

    // A click with no drag changes nothing.
    let before = rig.value(0);
    rig.clear_events();
    let node = rig.node("Peak");
    rig.fixture.click(&node);
    assert_eq!(rig.value(0), before, "a click moves nothing");
    assert!(rig.events.borrow()[0].is_empty(), "a click proposes nothing");
}

/// A double click reports once and moves nothing; a wheel turn over a node counts for that node and leaves the value
/// and the other node alone.
#[trial]
fn a_double_click_toggles_a_node_without_moving_it_and_the_wheel_over_it_counts_notches() {
    let mut rig = Rig::new();
    let before = rig.values.get();

    let at = rig.node("Peak").center();
    rig.fixture.click_at(at);
    assert_eq!(rig.toggles.get(), [0, 0], "one click is no double click");
    rig.fixture.click_at(at);
    assert_eq!(rig.toggles.get(), [1, 0], "the second click of a double click reports once, for its node");
    rig.fixture.settle();
    assert_eq!(rig.toggles.get(), [1, 0], "the report does not repeat");
    assert_eq!(rig.values.get(), before, "a double click moves nothing");
    assert!(rig.events.borrow().iter().all(Vec::is_empty), "a double click proposes nothing");

    rig.fixture.frame(vec![pointer::moved(at)]);
    rig.fixture.frame(vec![pointer::wheel_lines(1.0)]);
    rig.fixture.frame(Vec::new());
    let [peak, high_pass] = rig.wheel.get();
    assert!(peak != 0 && peak.abs() == 1, "one notch over the node counts as one: {peak}");
    assert_eq!(high_pass, 0, "the other node counts nothing");
    rig.fixture.frame(vec![pointer::wheel_lines(-1.0)]);
    rig.fixture.frame(Vec::new());
    assert_eq!(rig.wheel.get(), [0, 0], "a notch the other way counts the other way");
    assert_eq!(rig.values.get(), before, "the wheel moves nothing");
}

/// In a free wheel scope, hovering suffices and two sub-notch turns retain their distances.
#[trial]
fn a_hovered_node_reports_the_full_vertical_wheel_travel() {
    use craft_ui::runtime::env::{WheelScope, with_env};
    let travel = Rc::new(Cell::new(0.0_f32));
    let seen = travel.clone();
    let mut fixture = Fixture::new(move |ui| {
        let plot = ResponsePlot::new("Response", PlotAxis::LogFrequency, -30.0..=30.0).nodes(vec![PlotNode::new(
            "peak",
            "Peak",
            Bind::given(Mixed::each(PEAK)),
        )]);
        let out = with_env(ui, |env| env.wheel = Some(WheelScope::Free), |ui| plot.show(ui));
        for node in out.nodes {
            seen.set(seen.get() + node.wheel_points);
        }
    });
    fixture.room(vec2(700.0, 400.0)).settle();
    let at = fixture.by_label("Peak").expect("the node").center();
    fixture.frame(vec![pointer::moved(at)]);
    fixture.frame(vec![pointer::wheel(5.0)]);
    let first = travel.get();
    assert!(first > 0.0);
    fixture.frame(vec![pointer::wheel(-10.0)]);
    fixture.settle();
    assert_eq!(travel.get(), -first, "twice the distance in reverse must count twice as much");
}

/// A drag with the width's modifier held scrubs the width and leaves the point: up raises the width from where it stood,
/// the drag runs on as one width gesture that begins from the start and commits on release, and the point reports no
/// move and its drag does not end.
#[trial]
fn a_shift_drag_scrubs_the_width_and_leaves_the_point() {
    let point = Rc::new(Cell::new(Mixed::each(PEAK)));
    let width = Rc::new(Cell::new(1.0_f64));
    let events: Rc<RefCell<PointAndWidthEdits>> = Rc::default();
    let (held, wide, seen) = (point.clone(), width.clone(), events.clone());
    let mut fixture = Fixture::new(move |ui| {
        let (mut now, mut q) = (held.get(), wide.get());
        let shown = ResponsePlot::new("Equaliser", PlotAxis::LogFrequency, -30.0..=30.0)
            .nodes(vec![PlotNode::new("peak", "Peak", Bind::bound(&mut now)).width(Bind::bound(&mut q), craft_keymap::Mods::SHIFT)])
            .show(ui);
        for node in &shown.nodes {
            let mut seen = seen.borrow_mut();
            seen.0.extend(node.edit.events.iter().cloned());
            seen.1.extend(node.width.iter().flat_map(|width| width.events.iter().cloned()));
        }
        held.set(now);
        wide.set(q);
    });
    fixture.room(vec2(700.0, 400.0)).settle();
    let at = fixture.by_label("Peak").expect("the node").center();
    fixture.hold(Modifiers::SHIFT);
    fixture.drag_hold_at(at, vec2(0.0, -60.0));
    let mid = width.get();
    assert!(mid > 1.0, "dragging up with Shift raises the width: {mid}");
    assert_eq!(point.get(), Mixed::each(PEAK), "the point stays where it was");
    fixture.release_at(at + vec2(0.0, -60.0)).settle();
    fixture.hold(Modifiers::NONE);
    let seen = events.borrow();
    assert!(seen.0.iter().all(|event| !matches!(event, EditEvent::Cancel { .. })), "the point's drag never ends as refused: {:?}", seen.0);
    let begins = seen.1.iter().filter(|event| matches!(event, EditEvent::Begin { .. })).count();
    let commit = seen.1.iter().find_map(|event| match event {
        EditEvent::Commit { before, after, .. } => Some((*before, *after)),
        _ => None,
    });
    assert_eq!(begins, 1, "the scrub is one gesture: {:?}", seen.1);
    assert!(matches!(commit, Some((Mixed::Same(from), to)) if from == 1.0 && to > from), "it commits from the start: {commit:?}");
    assert_eq!(point.get(), Mixed::each(PEAK), "the release leaves the point too");
}

/// An editor that fixes its Q sensitivity keeps the same drag when its plot gets taller.
#[trial]
fn fixed_width_travel_is_independent_of_plot_height() {
    use craft_audio::ui::response::PlotKind;
    use craft_ui::runtime::env::RootEnv;
    use std::sync::Arc;
    let distance = 60.0;
    let scrub = |kind: PlotKind, travel: u16| {
        let width = Rc::new(Cell::new(1.0_f64));
        let wide = width.clone();
        let mut fixture = Fixture::new(move |ui| {
            let mut q = wide.get();
            let node = PlotNode::new("peak", "Peak", Bind::given(Mixed::each(PEAK)))
                .width(Bind::bound(&mut q), craft_keymap::Mods::SHIFT)
                .width_travel(travel);
            ResponsePlot::new("Response", PlotAxis::LogFrequency, -30.0..=30.0).kind(kind).nodes(vec![node]).show(ui);
            wide.set(q);
        });
        let mut root = RootEnv::default();
        root.sizes = Arc::new(craft_theme::AppSizes::parse(br#"{"all":{"size.plot.editor":320}}"#).expect("the sizes parse"));
        fixture.root(root).room(vec2(640.0, 600.0)).settle();
        let at = fixture.by_label("Peak").expect("the node").center();
        fixture.hold(Modifiers::SHIFT);
        fixture.drag_hold_at(at, vec2(0.0, -distance));
        fixture.release_at(at + vec2(0.0, -distance)).settle();
        width.get()
    };
    let travel = 40;
    let short = scrub(PlotKind::Standard, travel);
    let tall = scrub(PlotKind::Editor, travel);
    let octaves = f64::from(distance) / f64::from(travel);
    assert!((short.log2() - octaves).abs() < 0.0001, "include the distance travelled before the first drag report");
    assert!((short - tall).abs() < 0.0001, "same drag in both plots: {short}, {tall}");
    assert!(short > scrub(PlotKind::Standard, 80), "a longer travel is less sensitive");
}

/// A changed plot samples once per device column; a settled plot replays its paint.
#[trial]
fn the_curve_is_sampled_once_per_device_pixel_column() {
    let calls = Rc::new(Cell::new(0_usize));
    let counted = calls.clone();
    let revision = Rc::new(Cell::new(0_u64));
    let shown_revision = revision.clone();
    let mut fixture = Fixture::new(move |ui| {
        let counted = counted.clone();
        let nodes = (0..3)
            .map(|i| PlotNode::new(format!("node{i}"), format!("Node {i}"), Bind::given(Mixed::each([200.0 * f64::from(i + 1), 0.0]))))
            .collect();
        let _ = ResponsePlot::new("Response", PlotAxis::LogFrequency, -30.0..=30.0)
            .curve(PlotCurve::new(
                move |_| {
                    counted.set(counted.get() + 1);
                    Some(0.0)
                },
                shown_revision.get(),
            ))
            .nodes(nodes)
            .show(ui);
    });
    fixture.room(vec2(700.0, 400.0));

    fixture.pixels_per_point(1.0);
    fixture.settle();
    calls.set(0);
    fixture.room(vec2(650.0, 400.0));
    fixture.frame(Vec::new());
    let width = fixture.by_label("Response").expect("the plot is in the tree").rect.width();
    let changed = calls.get() as f32 / fixture.passes().max(1) as f32;
    assert!(changed > 0.5 * width && changed <= width, "a changed plot samples once per column: {changed} for {width} columns");
    fixture.settle();
    calls.set(0);
    fixture.frame(Vec::new());
    assert_eq!(calls.get(), 0, "a settled plot replays its paint without sampling");
    revision.set(1);
    fixture.frame(Vec::new());
    assert!(calls.get() > 0, "a changed revision resamples");
    fixture.settle();
    calls.set(0);
    fixture.pixels_per_point(2.0);
    fixture.frame(Vec::new());
    assert!(calls.get() > 0, "a changed pixel scale resamples");
}

/// The colour and the from and to points of each line segment in `shapes`.
fn segments(shapes: &[Shape]) -> Vec<(egui::Color32, egui::Pos2, egui::Pos2)> {
    shapes
        .iter()
        .filter_map(|shape| match shape {
            Shape::LineSegment { points, stroke } => Some((stroke.color, points[0], points[1])),
            _ => None,
        })
        .collect()
}

/// The colours of the paths a plot of a flat curve in `ink` strokes: its curve's.
fn curve_inks(ink: PlotInk) -> Vec<egui::Color32> {
    let mut fixture = Fixture::new(move |ui| {
        let _ = ResponsePlot::new("Response", PlotAxis::LogFrequency, -30.0..=30.0).curve(PlotCurve::new(|_| Some(0.0), 0)).ink(ink).show(ui);
    });
    fixture.room(vec2(700.0, 400.0));
    fixture.settle();
    fixture
        .frame_shapes()
        .into_iter()
        .filter_map(|shape| match shape {
            Shape::Path(path) if path.points.len() > 2 => match path.stroke.color {
                egui::epaint::ColorMode::Solid(color) => Some(color),
                _ => None,
            },
            _ => None,
        })
        .collect()
}

/// An equaliser draws the response the user shapes in the accent, as production's effect editors did: under
/// `PlotInk::Accent` the curve takes an ink the default series ink's curve does not.
#[trial]
fn an_accent_plot_curve_paints_in_another_ink_than_the_series_curve() {
    let (series, accent) = (curve_inks(PlotInk::Series), curve_inks(PlotInk::Accent));
    assert!(!series.is_empty() && !accent.is_empty(), "premise: both plots stroke their curve");
    assert!(accent.iter().any(|color| !series.contains(color)), "the accent curve takes its own ink: {accent:?} against {series:?}");
}

/// A plot's grid stands back from its curve as a panel's dividers do, not in the overlay grid drawn over a document:
/// production's grid was barely visible on its plot.
#[trial]
fn a_plot_grid_reads_in_the_divider_ink() {
    use craft_ui::display::Divider;
    let mut fixture = Fixture::new(|ui| {
        Divider::horizontal().show(ui);
        ResponsePlot::new("Response", PlotAxis::LogFrequency, -30.0..=30.0).show(ui);
    });
    fixture.room(vec2(700.0, 400.0));
    fixture.settle();
    let plot = fixture.by_label("Response").expect("the plot").rect;
    let lines = segments(&fixture.frame_shapes());
    let divider = lines.iter().find(|(_, from, _)| from.y < plot.top()).expect("the divider above the plot").0;
    let grid: Vec<_> = lines.iter().filter(|(_, from, to)| (from.x - to.x).abs() < 0.5 && plot.contains(*from)).collect();
    assert!(!grid.is_empty(), "the plot draws vertical grid lines");
    for (color, from, _) in grid {
        assert_eq!(*color, divider, "the grid line at x {} reads in the divider's ink", from.x);
    }
}

/// A node's ring sits inside the square that grabs it, as production's 16 px rings did, and the ring and its name read
/// in the band's state: an off band in the plot's faint label ink, an on band in another.
#[trial]
fn plot_node_rings_sit_inside_their_hit_square_and_read_their_state() {
    let mut fixture = Fixture::new(|ui| {
        ResponsePlot::new("Equaliser", PlotAxis::LogFrequency, -30.0..=30.0)
            .nodes(vec![
                PlotNode::new("peak", "1", Bind::given(Mixed::each(PEAK))),
                PlotNode::new("high-pass", "HP", Bind::given(Mixed::each(HIGH_PASS))).on(false),
            ])
            .show(ui);
    });
    fixture.room(vec2(700.0, 400.0));
    fixture.settle();
    let shapes = fixture.frame_shapes();
    let text_ink = |label: &str| {
        shapes
            .iter()
            .find_map(|shape| match shape {
                Shape::Text(text) if text.galley.text() == label => {
                    let color = text.galley.job.sections.first()?.format.color;
                    Some(if color == egui::Color32::PLACEHOLDER { text.fallback_color } else { color })
                }
                _ => None,
            })
            .unwrap_or_else(|| panic!("the text {label}"))
    };
    let ring = |label: &str| {
        let hit = fixture.by_label(label).unwrap_or_else(|| panic!("the node {label}")).rect;
        let ring = shapes
            .iter()
            .filter_map(|shape| match shape {
                Shape::Circle(circle) if hit.contains(circle.center) && circle.stroke.width > 0.0 => Some(*circle),
                _ => None,
            })
            .min_by(|a, b| a.radius.total_cmp(&b.radius))
            .unwrap_or_else(|| panic!("the ring of {label}"));
        (hit, ring)
    };
    for label in ["1", "HP"] {
        let (hit, ring) = ring(label);
        assert!(ring.radius + ring.stroke.width < hit.width() / 2.0, "{label}'s ring {ring:?} sits inside its hit square {hit:?}");
        assert_eq!(ring.stroke.color, text_ink(label), "{label}'s ring reads in its name's ink");
        let name = shapes
            .iter()
            .find_map(|shape| match shape {
                Shape::Text(text) if text.galley.text() == label => Some(text.galley.size().x),
                _ => None,
            })
            .unwrap_or_default();
        assert!(name <= 2.0 * ring.radius + 0.5, "{label}'s name, {name} wide, stands inside its ring {ring:?}");
    }
    let label_ink = text_ink("100");
    assert_eq!(ring("HP").1.stroke.color, label_ink, "an off band reads in the plot's faint label ink");
    assert_ne!(ring("1").1.stroke.color, label_ink, "an on band reads apart from an off one");
}

/// The step a node reports to assistive technology is how far an arrow moves its frequency, in hertz: on a log axis
/// a share of the axis, not that share read as hertz.
#[trial]
fn a_nodes_reported_step_is_what_an_arrow_moves_its_frequency() {
    let mut rig = Rig::new();
    let node = rig.node("Peak");
    rig.fixture.click(&node);
    let step = rig.fixture.tree().numeric_of(node.node).and_then(|numeric| numeric.step).expect("the node reports a step");
    let before = rig.value(0);
    rig.fixture.key(Key::ArrowRight, Modifiers::NONE);
    let after = rig.value(0);
    assert!(after.0 > before.0, "the arrow raises the frequency: {before:?} then {after:?}");
    assert!(near(step, after.0 - before.0, 1e-3), "the reported step {step} is the arrow's move {}", after.0 - before.0);
}

/// Each gives a node a square 60 points on a side: its hit square, or a ring as large.
static HIT: Adjust<ResponsePlotStyle> = Adjust::new("test.hit", |style, _| style.hit = 60.0);

/// A node whose hit square an app made larger stays inside the plot at the corner of the axes.
#[trial]
fn a_larger_node_stays_inside_the_plot() {
    let plot = Rc::new(Cell::new(egui::Rect::NOTHING));
    let seen = plot.clone();
    let mut fixture = Fixture::new(move |ui| {
        let mut at = Mixed::each([0.0, 1.0]);
        let shown = ResponsePlot::new("Curve", PlotAxis::Linear(0.0..=1.0), 0.0..=1.0)
            .nodes(vec![PlotNode::new("node", "N", Bind::bound(&mut at))])
            .adjust(&HIT)
            .show(ui);
        seen.set(shown.response.rect);
    });
    fixture.room(vec2(700.0, 400.0)).settle();
    let node = fixture.by_label("N").expect("the node").rect;
    assert!((node.size() - vec2(60.0, 60.0)).length() < 0.5, "{node:?}");
    assert!(plot.get().expand(0.5).contains_rect(node), "{node:?} in {:?}", plot.get());
}

/// A slow click on a node beside its centre leaves it where it is, still or with a drift smaller than slop: a drag puts
/// the node under the pointer. A drag past slop moves it.
#[trial]
fn a_slow_click_moves_no_node() {
    let mut rig = Rig::new();
    let beside = rig.node("Peak").center() + vec2(4.0, -4.0);
    for drift in [egui::Vec2::ZERO, vec2(1.0, -1.0)] {
        rig.fixture.advance(1.0).drag_slowly_at(beside, drift).settle();
        assert_eq!(rig.value(0), (PEAK[0], PEAK[1]), "a slow click that drifts by {drift:?}");
    }
    rig.fixture.advance(1.0).drag_at(beside, vec2(30.0, -20.0)).settle();
    let (x, y) = rig.value(0);
    assert!(x > PEAK[0] && y > PEAK[1], "right and up raise both: {x}, {y}");
}
