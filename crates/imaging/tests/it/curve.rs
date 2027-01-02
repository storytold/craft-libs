//! The curve editor: pointer and key editing of the points, the fields, the pencil, the corners and the AccessKit
//! nodes, driven through the editor as a host would show it.

use craft_behavior::EditEvent;
use craft_imaging::ui::ChannelColor;
use craft_imaging::ui::curve::{Curve, CurveChannel, CurveDomain, CurveEditor, CurveGraph, CurveRules};
use craft_theme::{Contrast, Mode};
use craft_ui::contract::{Bind, Show as _};
use craft_ui::runtime::env::Direction;
use craft_ui::style::DataChannel;
use craft_ui::testing::pointer::{moved, press, release, secondary};
use craft_ui::testing::{Fixture, Room, style, trial};
use egui::{Pos2, Vec2, pos2, vec2};
use std::cell::{Cell, RefCell};
use std::rc::Rc;

pub(crate) struct Rig {
    pub(crate) fixture: Fixture,
    curve: Rc<RefCell<Curve>>,
    pub(crate) selected: Rc<Cell<Option<usize>>>,
    /// The kind of each edit event, in order.
    kinds: Rc<RefCell<Vec<&'static str>>>,
    /// The key presses left in egui's input after the editor, which the app reads, in order.
    pub(crate) app_keys: Rc<RefCell<Vec<egui::Key>>>,
    origin: Pos2,
    scale: Vec2,
}

fn kind(event: &EditEvent<Curve>) -> &'static str {
    match event {
        EditEvent::Begin { .. } => "begin",
        EditEvent::Update { .. } => "update",
        EditEvent::Commit { .. } => "commit",
        EditEvent::Cancel { .. } => "cancel",
        EditEvent::Set { .. } => "set",
        _ => "other",
    }
}

fn rig(points: &[[f32; 2]]) -> Rig {
    rig_with(points, false)
}

/// [`rig`] with `tab_steps` and `end_delete_deselects` when `point_keys`.
pub(crate) fn rig_with(points: &[[f32; 2]], point_keys: bool) -> Rig {
    let curve = Curve::smooth(points.to_vec());
    let shared = Rc::new(RefCell::new(curve.clone()));
    let selected = Rc::new(Cell::new(None));
    let kinds = Rc::new(RefCell::new(Vec::new()));
    let app_keys = Rc::new(RefCell::new(Vec::new()));
    let (c, s, k, a) = (shared.clone(), selected.clone(), kinds.clone(), app_keys.clone());
    let channels =
        [CurveChannel::new("RGB", ChannelColor::Channel(DataChannel::Luma)), CurveChannel::new("Red", ChannelColor::Channel(DataChannel::Red))];
    let mut fixture = Fixture::new(move |ui| {
        let mut value = c.borrow().clone();
        let mut editor = CurveEditor::new("Curve", Bind::bound(&mut value)).channels(&channels).channel(0).selection(s.get());
        if point_keys {
            editor = editor.tab_steps().end_delete_deselects();
        }
        let out = editor.show(ui);
        for event in &out.edit.events {
            k.borrow_mut().push(kind(event));
        }
        s.set(out.selected);
        *c.borrow_mut() = value;
        let pressed = ui.input(|input| {
            input
                .events
                .iter()
                .filter_map(|event| if let egui::Event::Key { key, pressed: true, .. } = event { Some(*key) } else { None })
                .collect::<Vec<_>>()
        });
        a.borrow_mut().extend(pressed);
    });
    fixture.room(room());
    fixture.settle();
    let mut rig = Rig { fixture, curve: shared, selected, kinds, app_keys, origin: Pos2::ZERO, scale: Vec2::ZERO };
    rig.calibrate(&curve);
    rig
}

impl Rig {
    /// Maps levels to screen from the first and last point's nodes.
    fn calibrate(&mut self, curve: &Curve) {
        let points = curve.points().map(<[_]>::to_vec).unwrap_or_default();
        let (Some(first), Some(last)) = (points.first(), points.last()) else { return };
        let n = points.len();
        let a = self.fixture.by_label(&format!("Point 1 of {n}")).expect("the first point").center();
        let b = self.fixture.by_label(&format!("Point {n} of {n}")).expect("the last point").center();
        self.scale = vec2((b.x - a.x) / (last[0] - first[0]), (b.y - a.y) / (last[1] - first[1]));
        self.origin = pos2(a.x - first[0] * self.scale.x, a.y - first[1] * self.scale.y);
    }

    fn at(&self, q: [f32; 2]) -> Pos2 {
        pos2(self.origin.x + q[0] * self.scale.x, self.origin.y + q[1] * self.scale.y)
    }

    pub(crate) fn points(&self) -> Vec<[f32; 2]> {
        self.curve.borrow().points().map(<[_]>::to_vec).unwrap_or_default()
    }

    fn kinds(&self) -> Vec<&'static str> {
        self.kinds.borrow().clone()
    }

    pub(crate) fn press_at(&mut self, q: [f32; 2]) {
        let pos = self.at(q);
        self.fixture.frame(vec![moved(pos)]);
        self.fixture.frame(vec![press(pos)]);
    }

    /// Presses `px` screen pixels from the position of levels `q`.
    fn press_near(&mut self, q: [f32; 2], px: Vec2) {
        let pos = self.at(q) + px;
        self.fixture.frame(vec![moved(pos)]);
        self.fixture.frame(vec![press(pos)]);
    }

    fn release_near(&mut self, q: [f32; 2], px: Vec2) {
        self.fixture.frame(vec![release(self.at(q) + px)]);
        self.fixture.idle(1);
    }

    fn move_to(&mut self, q: [f32; 2]) {
        self.fixture.frame(vec![moved(self.at(q))]);
    }

    pub(crate) fn release_at(&mut self, q: [f32; 2]) {
        self.fixture.frame(vec![release(self.at(q))]);
        self.fixture.idle(1);
    }

    fn right_click_at(&mut self, q: [f32; 2]) {
        let pos = self.at(q);
        self.fixture.frame(vec![moved(pos)]);
        self.fixture.frame(vec![secondary(pos, true)]);
        self.fixture.frame(vec![secondary(pos, false)]);
        self.fixture.idle(1);
    }
}

/// The room is this many plot widths wide and tall: the editor at its greatest size and the rows under it.
const WIDE_PLOTS: u8 = 5;
const TALL_PLOTS: u8 = 6;

fn room() -> Vec2 {
    let unit = style::tokens(Mode::Light, Contrast::Standard).size.plot.width;
    Vec2::new(unit * f32::from(WIDE_PLOTS), unit * f32::from(TALL_PLOTS))
}

const IDENTITY: [[f32; 2]; 2] = [[0.0, 0.0], [255.0, 255.0]];
const THREE: [[f32; 2]; 3] = [[0.0, 0.0], [100.0, 100.0], [255.0, 255.0]];

/// A press on the empty plot adds a point there, and the drag that follows is one gesture.
#[trial]
fn a_press_on_the_empty_graph_adds_a_point_and_its_drag_is_one_gesture() {
    let mut rig = rig(&IDENTITY);
    rig.press_at([128.0, 128.0]);
    rig.move_to([128.0, 180.0]);
    rig.move_to([130.0, 200.0]);
    rig.release_at([130.0, 200.0]);
    assert_eq!(rig.points(), vec![[0.0, 0.0], [130.0, 200.0], [255.0, 255.0]]);
    let kinds = rig.kinds();
    assert_eq!(kinds.iter().filter(|k| **k == "begin").count(), 1, "{kinds:?}");
    assert_eq!(kinds.last(), Some(&"commit"), "{kinds:?}");
    assert_eq!(rig.selected.get(), Some(1));
}

/// An interior point dragged far off the plot goes, and comes back on re-entry within the same drag.
#[trial]
fn a_point_dragged_off_the_graph_goes_and_comes_back_within_one_gesture() {
    let mut rig = rig(&THREE);
    rig.press_at([100.0, 100.0]);
    rig.move_to([100.0, 130.0]);
    let off = Pos2::new(rig.at([100.0, 100.0]).x, rig.origin.y + 600.0);
    rig.fixture.frame(vec![moved(off)]);
    assert_eq!(rig.points().len(), 2, "removed while off the graph");
    rig.move_to([140.0, 140.0]);
    rig.release_at([140.0, 140.0]);
    assert_eq!(rig.points(), vec![[0.0, 0.0], [140.0, 140.0], [255.0, 255.0]]);
    assert_eq!(rig.kinds().iter().filter(|k| **k == "begin").count(), 1);

    // Past the grab radius below the plot it is removed too.
    let mut rig = self::rig(&[[0.0, 0.0], [100.0, 0.0], [255.0, 255.0]]);
    rig.press_at([100.0, 0.0]);
    rig.move_to([100.0, 0.0]);
    rig.fixture.frame(vec![moved(rig.at([100.0, 0.0]) + vec2(0.0, 40.0))]);
    assert_eq!(rig.points().len(), 2, "removed past the radius");
}

/// A press up to 15 px from a point (straight or diagonal) grabs it; a press 30 px away adds a new one.
#[trial]
fn a_press_near_a_point_grabs_it_and_a_press_far_from_it_adds_one() {
    for offset in [vec2(15.0, 0.0), vec2(0.0, -15.0), vec2(10.0, 10.0)] {
        let mut rig = rig(&THREE);
        rig.press_near([100.0, 100.0], offset);
        rig.release_near([100.0, 100.0], offset);
        assert_eq!(rig.points().len(), 3, "grabbed at {offset:?}");
        assert_eq!(rig.selected.get(), Some(1), "grabbed at {offset:?}");
    }
    let mut rig = rig(&THREE);
    rig.press_near([100.0, 100.0], vec2(30.0, 0.0));
    rig.release_near([100.0, 100.0], vec2(30.0, 0.0));
    assert_eq!(rig.points().len(), 4, "a press 30 px away adds a point");
}

/// A right-click on the empty graph drops the selection and adds no point; a right-click on an inner point removes it.
#[trial]
fn a_right_click_on_the_empty_graph_deselects_and_on_a_point_removes_it() {
    let mut rig = rig(&THREE);
    rig.press_at([100.0, 100.0]);
    rig.release_at([100.0, 100.0]);
    assert_eq!(rig.selected.get(), Some(1));
    rig.right_click_at([180.0, 20.0]);
    assert_eq!(rig.selected.get(), None, "a right-click on the empty graph deselects");
    assert_eq!(rig.points(), THREE.to_vec(), "and adds no point");
    rig.right_click_at([100.0, 100.0]);
    assert_eq!(rig.points(), vec![[0.0, 0.0], [255.0, 255.0]], "a right-click on a point removes it");
}

/// Where two points are closer than the grab radius, a press nearer the second grabs the second.
#[trial]
fn where_grab_areas_overlap_the_nearest_point_is_grabbed() {
    let per_px = 1.0 / rig(&THREE).scale.x;
    let points = [[0.0, 0.0], [100.0, 100.0], [100.0 + 8.0 * per_px, 100.0], [255.0, 255.0]];
    let mut rig = rig(&points);
    rig.press_near(points[2], vec2(3.0, 0.0));
    rig.release_near(points[2], vec2(3.0, 0.0));
    assert_eq!(rig.points().len(), 4);
    assert_eq!(rig.selected.get(), Some(2));
}

/// A stationary click that grabs a point outside the plot keeps the point.
#[trial]
fn a_click_that_grabs_a_point_outside_the_plot_keeps_it() {
    let points = [[0.0, 0.0], [100.0, 0.0], [255.0, 255.0]];
    let mut rig = rig(&points);
    let below = vec2(0.0, 15.0);
    rig.press_near([100.0, 0.0], below);
    rig.release_near([100.0, 0.0], below);
    assert_eq!(rig.points().len(), 3);
    assert_eq!(rig.selected.get(), Some(1));
}

/// In a column narrower than the plot width (a narrow panel), the graph narrows to the column: its last point stays
/// inside the room, not past its end.
#[trial]
fn a_graph_in_a_column_narrower_than_a_plot_stays_inside_it() {
    let plot = style::tokens(Mode::Light, Contrast::Standard).size.plot;
    let room = Vec2::new((plot.width + plot.height) / 2.0, plot.width * f32::from(TALL_PLOTS));
    let mut fixture = Fixture::new(|ui| {
        let mut value = Curve::smooth(IDENTITY.to_vec());
        let _ = CurveEditor::new("Curve", Bind::bound(&mut value)).bars(false).fields(false).show(ui);
    });
    fixture.room(room);
    fixture.settle();
    let last = fixture.by_label("Point 2 of 2").expect("the last point").center();
    assert!(last.x <= fixture.shown().left() + room.x, "the graph's end {last:?} lies inside the room {room:?}");
}

/// A value curve's accent channel draws in every theme's accent, apart from the neutral text-coloured curve and from
/// every data channel's.
#[trial]
fn an_accent_curve_draws_in_the_accent_apart_from_the_other_channels() {
    let ctx = egui::Context::default();
    for (theme, tokens) in style::themes_at(Contrast::Standard) {
        style::with_cx(&ctx, &tokens, craft_theme::Variant::SECONDARY, craft_theme::ControlSize::Md, |cx| {
            let accent = ChannelColor::Accent.curve(cx);
            assert_eq!(accent, cx.color(cx.tokens.color.accent.indicator), "{theme}: the accent curve is the accent");
            let neutral = ChannelColor::Channel(DataChannel::Luma).curve(cx);
            assert_ne!(accent, neutral, "{theme}: the accent curve is not the neutral one");
        });
    }
}

/// A grading panel's master curve (a bare plot's neutral channel) draws in the luminance ink its scopes draw luma in;
/// an image editor's framed plot keeps the neutral curve in the text ink.
#[trial]
fn a_bare_plots_master_curve_takes_the_luma_ink_where_a_framed_plot_keeps_the_text_ink() {
    use craft_imaging::ui::curve::CurvePlot;
    use egui::epaint::ColorMode;

    fn curve_inks(shape: egui::Shape, out: &mut Vec<egui::Color32>) {
        match shape {
            egui::Shape::Vec(shapes) => shapes.into_iter().for_each(|shape| curve_inks(shape, out)),
            egui::Shape::Path(path) if !path.closed && path.points.len() > 16 => {
                if let ColorMode::Solid(color) = path.stroke.color {
                    out.push(color);
                }
            }
            _ => {}
        }
    }
    let theme = craft_theme::ThemeId::parse("craft.studio").expect("a built-in theme");
    let tokens = style::themes_at(Contrast::Standard)
        .into_iter()
        .find_map(|(name, tokens)| (name == "studio.dark").then_some(tokens))
        .expect("Studio's dark tokens");
    let (luma, text) = (craft_ui::style::rgba_color(tokens.color.data.luma), craft_ui::style::rgba_color(tokens.color.text.normal));
    assert_ne!(luma, text, "the theme's luma and text inks differ, so the trial tells them apart");
    let paint = |plot: CurvePlot| {
        let mut fixture = Fixture::new(move |ui| {
            let mut value = Curve::smooth(vec![[0.0, 0.0], [128.0, 160.0], [255.0, 255.0]]);
            CurveGraph::new("Curve", Bind::bound(&mut value)).plot(plot).show(ui);
        });
        fixture.theme_id(theme.clone()).theme(Mode::Dark, Contrast::Standard).room(room());
        fixture.settle().record_paint();
        fixture.frame(Vec::new());
        let mut inks = Vec::new();
        for clipped in fixture.take_paint().map(|paint| paint.shapes).unwrap_or_default() {
            curve_inks(clipped.shape, &mut inks);
        }
        inks
    };
    assert_eq!(paint(CurvePlot::Bare), vec![luma], "the bare plot's master curve is in the luma ink");
    assert_eq!(paint(CurvePlot::Framed), vec![text], "the framed plot's neutral curve is in the text ink");
}

/// Shown in a panel, the editor's rect holds the whole editor: the Input and Output fields and the hint lie under the
/// graph and inside the area the editor took, not clipped below it.
#[trial]
fn the_fields_and_the_hint_show_under_the_graph_inside_the_editor() {
    const HINT: &str = "Click to add a point";
    let curve = Rc::new(RefCell::new(Curve::smooth(THREE.to_vec())));
    let shared = curve.clone();
    let mut fixture = Fixture::new(move |ui| {
        let mut value = shared.borrow().clone();
        let _ = CurveEditor::new("Curve", Bind::bound(&mut value)).hint(HINT).show(ui);
    });
    fixture.in_room(Room::Panel);
    fixture.settle();
    let shown = fixture.shown();
    let corner = fixture.by_label("Point 1 of 3").expect("the first point").center();
    let input = fixture.by_label("Input").expect("the Input field").rect;
    let hint = fixture.texts().iter().find(|text| text.text == HINT).expect("the hint is painted").rect;
    assert!(input.top() > corner.y, "the fields sit under the graph: {input:?}, point at {corner:?}");
    assert!(hint.top() >= input.bottom(), "the hint sits under the fields: {hint:?}, {input:?}");
    for (part, rect) in [("Input", input), ("hint", hint)] {
        assert!(shown.contains_rect(rect), "{part} {rect:?} lies inside the editor's area {shown:?}");
    }
}

/// Hue points can all be removed and the sampled curve joins at the periodic seam.
#[trial]
fn a_hue_curve_lets_any_point_go_and_wraps_its_ends() {
    fn graph(domain: CurveDomain) -> (Fixture, Rc<RefCell<Curve>>) {
        let curve = Rc::new(RefCell::new(Curve::smooth(vec![[100.0, 200.0], [900.0, 800.0]])));
        let shared = curve.clone();
        let mut fixture = Fixture::new(move |ui| {
            let mut value = shared.borrow().clone();
            CurveGraph::new("Curve", Bind::bound(&mut value)).levels(1000).domain(domain).show(ui);
            *shared.borrow_mut() = value;
        });
        fixture.room(room());
        fixture.settle();
        (fixture, curve)
    }

    let (mut fixture, curve) = graph(CurveDomain::Hue);
    let levels = 1000.0;
    let sampled = Curve::sampled(curve.borrow().points().expect("points"), levels, CurveDomain::Hue);
    assert!((sampled[0] - sampled[sampled.len() - 1]).abs() < 0.01, "the two sides of the seam meet");
    let first = fixture.by_label("Point 1 of 2").expect("first point").center();
    let last = fixture.by_label("Point 2 of 2").expect("last point").center();
    for (pos, remaining) in [(first, 1), (last, 0)] {
        fixture.frame(vec![moved(pos)]);
        fixture.frame(vec![secondary(pos, true)]);
        fixture.frame(vec![secondary(pos, false)]);
        assert_eq!(curve.borrow().points().expect("points").len(), remaining);
    }
    let empty = Curve::sampled(curve.borrow().points().expect("points"), levels, CurveDomain::Hue);
    assert!(empty.iter().all(|value| (*value - levels / 2.0).abs() < 0.01), "an empty hue curve is at the middle level");

    let (mut tone, value) = graph(CurveDomain::Tone);
    let end = tone.by_label("Point 1 of 2").expect("first point").center();
    tone.frame(vec![moved(end)]);
    tone.frame(vec![secondary(end, true)]);
    tone.frame(vec![secondary(end, false)]);
    assert_eq!(value.borrow().points().expect("points").len(), 2, "tone endpoints stay");
}

/// The same point must read identically on a dense curve and on a three-point reference,
/// including on the first frame after a move, a corner change or a change of display units.
#[trial]
fn a_dense_curves_point_description_tracks_its_position_corner_and_units() {
    let state = Rc::new(Cell::new((128.0, false, false)));
    let shown = state.clone();
    let formats = Rc::new(Cell::new(0));
    let calls = formats.clone();
    let mut fixture = Fixture::new(move |ui| {
        let (output, corner, percent) = shown.get();
        for (label, count) in [("Reference", 3), ("Small", 65), ("Dense", 129)] {
            let mut points: Vec<_> = (0..count).map(|i| [256.0 * i as f32 / (count - 1) as f32; 2]).collect();
            points[count / 2][1] = output;
            let mut corners = vec![false; count];
            corners[count / 2] = corner;
            let mut value = Curve::from_parts(points, corners);
            let graph = CurveGraph::new(label, Bind::bound(&mut value)).levels(256).max_points(count).corners();
            let mut graph = if percent { graph.percent() } else { graph };
            if count == 129 {
                graph.point_formats = Some(&calls);
            }
            graph.show(ui);
        }
    });
    fixture.room(room()).settle();
    let cold = formats.replace(0);
    assert!(cold > 0, "the first pass formats the dense graph's points");
    fixture.idle(1);
    assert_eq!(formats.get(), 0, "an unchanged graph reuses every point name and description");
    for change in [(160.0, false, false), (160.0, true, false), (160.0, true, true), (128.0, false, false)] {
        state.set(change);
        fixture.idle(1);
        let description = |label: &str| {
            let point = fixture.by_label(label).expect("middle point");
            fixture.tree().description_of(point.node).expect("point value").to_owned()
        };
        assert_eq!(description("Point 65 of 129"), description("Point 2 of 3"), "{change:?}");
        assert_eq!(description("Point 33 of 65"), description("Point 2 of 3"), "{change:?}");
    }
}

/// A graph that fills its width takes a wide room past the default graph's greatest side, and stops growing in height
/// at `size.plot.grown`, so a wide panel's curve is neither a small square nor taller than the panel needs.
#[trial]
fn a_graph_that_fills_its_width_takes_a_wide_room_and_caps_its_height() {
    fn graph(fill: bool, room: Vec2) -> egui::Rect {
        let mut fixture = Fixture::new(move |ui| {
            let mut value = Curve::smooth(vec![[0.0, 0.0], [255.0, 255.0]]);
            let graph = CurveGraph::new("Curve", Bind::bound(&mut value));
            let graph = if fill { graph.fill_width() } else { graph };
            graph.show(ui);
        });
        fixture.room(room);
        fixture.settle();
        fixture.by_label("Curve").expect("the graph").rect
    }

    let grown = style::tokens(Mode::Light, Contrast::Standard).size.plot.grown;
    let wide = Vec2::new(grown * 2.0, grown * 3.0);
    let (plain, filled) = (graph(false, wide), graph(true, wide));
    assert!(filled.width() > plain.width(), "the graph that fills its width is wider than the default one: {filled:?}, {plain:?}");
    assert!(filled.width() <= wide.x, "it stays inside its room: {filled:?} in {wide:?}");
    assert!(filled.height() < filled.width(), "past its greatest height it is wider than tall: {filled:?}");
    assert!(filled.height() <= grown, "no taller than its greatest height: {filled:?}");

    let narrow = Vec2::new(plain.width(), grown * 3.0);
    let small = graph(true, narrow);
    assert!(small.height() >= small.width() * 0.99, "below its greatest height it is as tall as it is wide: {small:?}");
}

/// Under a right-to-left interface the graph keeps input running left to right: the platform reads its axis as left
/// to right, a lower input's point stays left of a higher one's, and Right Arrow nudges the selected point to a higher
/// input.
#[trial]
fn a_graph_keeps_its_axis_left_to_right_under_right_to_left() {
    let curve = Rc::new(RefCell::new(Curve::smooth(THREE.to_vec())));
    let selected = Rc::new(Cell::new(None));
    let (shared, held) = (curve.clone(), selected.clone());
    let mut fixture = Fixture::new(move |ui| {
        let mut value = shared.borrow().clone();
        let graph = CurveGraph::new("Curve", Bind::bound(&mut value));
        let out = match held.get() {
            Some(at) => graph.selection(at),
            None => graph,
        }
        .show(ui);
        held.set(out.selected);
        *shared.borrow_mut() = value;
    });
    fixture.room(room());
    fixture.direction(Direction::Rtl);
    fixture.settle();
    let graph = fixture.by_label("Curve").expect("the graph").node;
    assert!(fixture.tree().in_ltr_axis(graph), "the platform reads the graph's axis as left to right");
    let (low, middle) = (fixture.by_label("Point 1 of 3").expect("first point"), fixture.by_label("Point 2 of 3").expect("middle point"));
    assert!(low.center().x < middle.center().x, "input 0 lies left of input 100: {:?}, {:?}", low.rect, middle.rect);
    fixture.frame(vec![moved(middle.center())]);
    fixture.frame(vec![press(middle.center())]);
    fixture.frame(vec![release(middle.center())]);
    fixture.idle(1);
    assert_eq!(selected.get(), Some(1), "the click selects the middle point");
    fixture.key(egui::Key::ArrowRight, egui::Modifiers::NONE).idle(1);
    let input = curve.borrow().points().expect("points")[1][0];
    assert!(input > 100.0, "Right Arrow raises the input: {input}");
}

/// Both hue tracks cover the same closed spectrum at their respective resolutions.
#[trial]
fn hue_tracks_share_the_same_closed_spectrum() {
    let coarse = crate::ui::adjust::hue_saturation::hue_stops(13);
    let fine = crate::ui::adjust::hue_saturation::hue_stops(37);
    assert!(coarse.len() < fine.len());
    assert_eq!(coarse.first(), coarse.last());
    assert_eq!(fine.first(), fine.last());
    assert!(coarse.iter().zip(fine.iter().step_by(3)).all(|(a, b)| a == b));
}

/// The deprecated associated `can_delete` and `delete` keep the tone-curve rules they had: the end points stay and two
/// points remain, whatever domain the new methods are given.
#[trial]
#[allow(deprecated)]
fn the_deprecated_delete_keeps_the_tone_curve_rules() {
    let three = vec![[0.0, 0.0], [128.0, 100.0], [255.0, 255.0]];
    assert!(!CurveRules::can_delete(&three, 0), "the first end point stays");
    assert!(CurveRules::can_delete(&three, 1));
    assert!(!CurveRules::can_delete(&three, 2), "the last end point stays");
    assert!(!CurveRules::can_delete(&three, 3), "past the end");
    assert!(!CurveRules::can_delete(&three[..2], 1), "a curve keeps two points");
    let mut points = three.clone();
    assert!(!CurveRules::delete(&mut points, 0));
    assert!(CurveRules::delete(&mut points, 1));
    assert_eq!(points, vec![[0.0, 0.0], [255.0, 255.0]]);
    assert!(!CurveRules::delete(&mut points, 1), "two points remain");
    // The methods follow the rules' domain: a free curve lets its end points go.
    let free = CurveRules::new(255.0, 16).domain(CurveDomain::Free);
    assert!(free.can_delete_point(&three, 0));
    let tone = CurveRules::new(255.0, 16);
    for i in 0..4 {
        assert_eq!(tone.can_delete_point(&three, i), CurveRules::can_delete(&three, i), "point {i}");
    }
}

/// A graph whose edit target changes during a point drag or a pencil stroke cancels it with `HostChanged`, even when
/// the new target holds the same curve: the rest of the press edits neither target.
#[trial]
fn changing_a_graphs_edit_target_cancels_a_drag_with_equal_curves() {
    use craft_behavior::CancelReason;

    for pencil in [false, true] {
        let current = Rc::new(Cell::new(0_usize));
        let curves = Rc::new([RefCell::new(Curve::smooth(THREE.to_vec())), RefCell::new(Curve::smooth(THREE.to_vec()))]);
        let events = Rc::new(RefCell::new(Vec::<(usize, &'static str, Option<CancelReason>)>::new()));
        let rect = Rc::new(Cell::new(egui::Rect::NOTHING));
        let (target, shown, recorded, area) = (current.clone(), curves.clone(), events.clone(), rect.clone());
        let mut fixture = Fixture::new(move |ui| {
            let at = target.get();
            let mut value = shown[at].borrow().clone();
            let graph = CurveGraph::new("Curve", Bind::bound(&mut value)).edit_target(at);
            let out = if pencil { graph.pencil().show(ui) } else { graph.show(ui) };
            *shown[at].borrow_mut() = value;
            area.set(out.edit.response.rect);
            let reason = |event: &EditEvent<Curve>| if let EditEvent::Cancel { reason, .. } = event { Some(*reason) } else { None };
            recorded.borrow_mut().extend(out.edit.events.iter().map(|event| (at, kind(event), reason(event))));
        });
        fixture.room(room());
        fixture.settle();
        let from = if pencil { rect.get().center() } else { fixture.by_label("Point 2 of 3").expect("the middle point").center() };
        let step = vec2(10.0, -20.0);
        fixture.drag_hold_at(from, step);
        let dragged = curves[0].borrow().clone();
        assert_ne!(dragged, Curve::smooth(THREE.to_vec()), "the drag edits the first target (pencil: {pencil})");

        *curves[1].borrow_mut() = dragged.clone();
        current.set(1);
        fixture.frame(vec![moved(from + step * 2.0)]);
        fixture.frame(vec![release(from + step * 2.0)]);
        fixture.idle(1);
        assert_eq!(*curves[1].borrow(), dragged, "the rest of the press leaves the second target (pencil: {pencil})");
        let events = events.borrow();
        let second: Vec<_> = events.iter().filter(|(at, ..)| *at == 1).collect();
        assert!(
            second.iter().any(|(_, name, reason)| *name == "cancel" && *reason == Some(CancelReason::HostChanged)),
            "the drag ends with HostChanged (pencil: {pencil}): {second:?}"
        );
        assert!(second.iter().all(|(_, name, _)| *name == "cancel"), "the second target gets no edit but the cancel (pencil: {pencil}): {second:?}");
    }
}
