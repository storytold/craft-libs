//! The curve editor: pointer and key editing of the points, the fields, the pencil, the corners and the AccessKit
//! nodes, driven through the editor as a host would show it.

use craft_behavior::EditEvent;
use craft_imaging::ui::ChannelColor;
use craft_imaging::ui::curve::{Curve, CurveChannel, CurveDomain, CurveEditor, CurveEnd, CurveGraph, CurveRules};
use craft_theme::{Contrast, Mode};
use craft_ui::contract::{Bind, Show as _};
use craft_ui::runtime::env::Direction;
use craft_ui::testing::input::key_press;
use craft_ui::testing::pointer::{moved, press, release, secondary};
use craft_ui::testing::{Fixture, Room, style, trial};
use egui::{Pos2, Vec2, pos2, vec2};
use std::cell::{Cell, RefCell};
use std::rc::Rc;

pub(crate) struct Rig {
    pub(crate) fixture: Fixture,
    curve: Rc<RefCell<Curve>>,
    pub(crate) selected: Rc<Cell<Option<usize>>>,
    /// The end the last pass reported for the clipping display.
    clipping: Rc<Cell<Option<CurveEnd>>>,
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
    rig_in(points, Setup::default())
}

/// [`rig`] with `tab_steps` and `end_delete_deselects` when `point_keys`.
pub(crate) fn rig_with(points: &[[f32; 2]], point_keys: bool) -> Rig {
    rig_in(points, Setup { point_keys, ..Setup::default() })
}

/// How a rig shows its editor.
#[derive(Clone, Copy)]
struct Setup {
    room: Vec2,
    input_sliders: bool,
    plot_height: Option<f32>,
    pencil: bool,
    point_keys: bool,
    show_clipping: bool,
}

impl Default for Setup {
    fn default() -> Self {
        Setup { room: room(), input_sliders: false, plot_height: None, pencil: false, point_keys: false, show_clipping: false }
    }
}

/// The setup of the Curves adjustment: input sliders, in a room of `room`.
fn sliders_in(room: Vec2) -> Setup {
    Setup { room, input_sliders: true, plot_height: None, pencil: false, point_keys: false, show_clipping: false }
}

fn rig_in(points: &[[f32; 2]], setup: Setup) -> Rig {
    let curve = Curve::smooth(points.to_vec());
    let shared = Rc::new(RefCell::new(curve.clone()));
    let selected = Rc::new(Cell::new(None));
    let clipping = Rc::new(Cell::new(None));
    let kinds = Rc::new(RefCell::new(Vec::new()));
    let app_keys = Rc::new(RefCell::new(Vec::new()));
    let (c, s, k, a, clip) = (shared.clone(), selected.clone(), kinds.clone(), app_keys.clone(), clipping.clone());
    let channels = [CurveChannel::new("RGB", ChannelColor::Neutral), CurveChannel::new("Red", ChannelColor::Red)];
    let mut fixture = Fixture::new(move |ui| {
        let mut value = c.borrow().clone();
        let mut editor = CurveEditor::new("Curve", Bind::bound(&mut value)).channels(&channels).channel(0).selection(s.get());
        if setup.point_keys {
            editor = editor.tab_steps().end_delete_deselects();
        }
        if setup.input_sliders {
            editor = editor.input_sliders();
        }
        if let Some(height) = setup.plot_height {
            editor = editor.plot_height(height);
        }
        if setup.pencil {
            editor = editor.pencil();
        }
        let out = editor.show_clipping(setup.show_clipping).show(ui);
        for event in &out.edit.events {
            k.borrow_mut().push(kind(event));
        }
        s.set(out.selected);
        clip.set(out.clipping);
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
    fixture.room(setup.room);
    fixture.settle();
    let mut rig = Rig { fixture, curve: shared, selected, clipping, kinds, app_keys, origin: Pos2::ZERO, scale: Vec2::ZERO };
    if !setup.pencil {
        rig.calibrate(&curve);
    }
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
            assert_eq!(accent, cx.color(cx.tokens.color.accent.solid), "{theme}: the accent curve is the accent");
            let neutral = ChannelColor::Neutral.curve(cx);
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

const BLACK_SLIDER: &str = "Input levels, Black input";
const WHITE_SLIDER: &str = "Input levels, White input";
const LIFTED: [[f32; 2]; 3] = [[0.0, 30.0], [128.0, 128.0], [255.0, 220.0]];

impl Rig {
    /// The centre of the input slider named `name`.
    fn slider(&self, name: &str) -> Pos2 {
        self.fixture.by_label(name).unwrap_or_else(|| panic!("the {name} slider shows")).center()
    }

    /// Drags the input slider `name` to input `level`, in steps, and releases it there.
    fn drag_slider(&mut self, name: &str, level: f32) {
        let from = self.slider(name);
        let to = pos2(self.at([level, 0.0]).x, from.y);
        self.fixture.frame(vec![moved(from)]);
        self.fixture.frame(vec![press(from)]);
        for step in 1..=4 {
            self.fixture.frame(vec![moved(from + (to - from) * step as f32 / 4.0)]);
        }
        self.fixture.frame(vec![release(to)]);
        self.fixture.idle(1);
    }
}

/// The black slider moves the black end point's input and keeps its output, as one gesture that selects the point;
/// the white slider does the same for the white end point.
#[trial]
fn the_input_sliders_move_the_end_inputs_and_keep_their_outputs() {
    let mut rig = rig_in(&LIFTED, sliders_in(room()));
    rig.drag_slider(BLACK_SLIDER, 40.0);
    assert_eq!(rig.points(), vec![[40.0, 30.0], [128.0, 128.0], [255.0, 220.0]]);
    assert_eq!(rig.selected.get(), Some(0), "the black end point is selected, so the Input field follows it");
    let kinds = rig.kinds();
    assert_eq!(kinds.iter().filter(|k| **k == "begin").count(), 1, "{kinds:?}");
    assert!(kinds.contains(&"update"), "the preview follows the drag: {kinds:?}");
    assert_eq!(kinds.last(), Some(&"commit"), "{kinds:?}");
    rig.drag_slider(WHITE_SLIDER, 200.0);
    assert_eq!(rig.points(), vec![[40.0, 30.0], [128.0, 128.0], [200.0, 220.0]]);
    assert_eq!(rig.selected.get(), Some(2));
}

/// An end point keeps 4 levels from its neighbour's input: an interior point, or the other end point of a straight curve.
#[trial]
fn an_end_point_keeps_four_levels_from_its_neighbour() {
    let mut rig = rig_in(&LIFTED, sliders_in(room()));
    rig.drag_slider(BLACK_SLIDER, 200.0);
    assert_eq!(rig.points()[0], [124.0, 30.0]);
    rig.drag_slider(WHITE_SLIDER, 20.0);
    assert_eq!(rig.points()[2], [132.0, 220.0]);
    let mut rig = rig_in(&IDENTITY, sliders_in(room()));
    rig.drag_slider(WHITE_SLIDER, 0.0);
    assert_eq!(rig.points(), vec![[0.0, 0.0], [4.0, 255.0]]);
    let mut rig = rig_in(&IDENTITY, sliders_in(room()));
    rig.drag_slider(BLACK_SLIDER, 255.0);
    assert_eq!(rig.points(), vec![[251.0, 0.0], [255.0, 255.0]]);
}

/// One frame that moves both ends of a straight curve towards each other keeps the gap between them.
#[trial]
fn both_ends_moved_in_one_frame_keep_their_gap() {
    let mut rig = rig_in(&[[90.0, 0.0], [105.0, 255.0]], sliders_in(room()));
    // The drag leaves the keys on the black slider.
    rig.drag_slider(BLACK_SLIDER, 100.0);
    assert_eq!(rig.points()[0][0], 100.0);
    let white = rig.slider(WHITE_SLIDER);
    rig.fixture.frame(vec![moved(white + vec2(6.0, 0.0))]);
    rig.fixture.frame(vec![key_press(egui::Key::ArrowRight, egui::Modifiers::NONE), turn(vec2(0.0, -10.0), egui::Modifiers::NONE)]);
    rig.fixture.idle(1);
    let (black, white) = (rig.points()[0][0], rig.points()[1][0]);
    assert!(black > 100.0, "the arrow moved the black end: {black}");
    assert!(white - black >= 4.0, "black {black}, white {white}");
}

/// A slider dragged on past its bound stays at the bound while the drag goes on: it follows the pointer back inside the
/// bound, and the release commits the one gesture.
#[trial]
fn an_input_slider_dragged_past_its_bound_keeps_its_drag() {
    let mut rig = rig_in(&LIFTED, sliders_in(room()));
    for (name, end, past, bound, back) in
        [(BLACK_SLIDER, 0, [150.0, 170.0, 200.0], 124.0, 60.0), (WHITE_SLIDER, 2, [100.0, 80.0, 40.0], 132.0, 190.0)]
    {
        let from = rig.slider(name);
        let to = |rig: &Rig, level: f32| pos2(rig.at([level, 0.0]).x, from.y);
        let start = rig.kinds().len();
        rig.fixture.frame(vec![moved(from)]);
        rig.fixture.frame(vec![press(from)]);
        for level in past {
            let at = to(&rig, level);
            rig.fixture.frame(vec![moved(at)]);
            assert_eq!(rig.points()[end][0], bound, "{name}: past the bound, at {level}");
            rig.fixture.frame(vec![moved(at)]).frame(vec![moved(at + vec2(0.0, 1.0))]);
            let (shown, at_bound) = (rig.slider(name).x, to(&rig, bound).x);
            assert!((shown - at_bound).abs() < 0.5, "{name}: held at {level}, the slider shows at x {shown}, the bound is at {at_bound}");
        }
        let at = to(&rig, back);
        rig.fixture.frame(vec![moved(at)]);
        assert_eq!(rig.points()[end][0], back, "{name}: back inside the bound");
        rig.fixture.frame(vec![release(at)]);
        rig.fixture.idle(1);
        let kinds = rig.kinds()[start..].to_vec();
        assert_eq!(kinds.iter().filter(|kind| **kind == "begin").count(), 1, "{name}: {kinds:?}");
        assert!(!kinds.contains(&"cancel"), "{name}: {kinds:?}");
        assert_eq!(kinds.last(), Some(&"commit"), "{name}: {kinds:?}");
        assert_eq!(rig.points()[end][0], back, "{name}: committed where it was released");
    }
}

/// A neighbour between whole levels still leaves at least 4 levels to the end a slider moves, which lands on a whole level.
#[trial]
fn an_end_point_keeps_four_levels_from_a_neighbour_between_levels() {
    let mut rig = rig_in(&[[0.0, 30.0], [10.7, 100.0], [244.3, 150.0], [255.0, 220.0]], sliders_in(room()));
    rig.drag_slider(BLACK_SLIDER, 200.0);
    rig.drag_slider(WHITE_SLIDER, 20.0);
    let points = rig.points();
    let (black, white) = (points[0][0], points[3][0]);
    assert!(points[1][0] - black >= 4.0, "the black end {black} keeps 4 levels from {}", points[1][0]);
    assert!(white - points[2][0] >= 4.0, "the white end {white} keeps 4 levels from {}", points[2][0]);
    assert!(black.fract() == 0.0 && white.fract() == 0.0, "the ends land on whole levels: {black}, {white}");
}

/// Moving one input slider leaves the other end where it is, even where that end sits closer than 4 levels to its
/// neighbour: the bound holds only for the end that moves.
#[trial]
fn one_input_slider_leaves_the_other_end_alone() {
    let close = [[10.0, 0.0], [11.0, 128.0], [255.0, 255.0]];
    let mut rig = rig_in(&close, sliders_in(room()));
    rig.drag_slider(WHITE_SLIDER, 240.0);
    assert_eq!(rig.points(), vec![[10.0, 0.0], [11.0, 128.0], [240.0, 255.0]], "a drag of the white slider");
    let white = rig.slider(WHITE_SLIDER);
    focus_sliders(&mut rig, white);
    rig.fixture.frame(vec![moved(white - vec2(6.0, 0.0))]);
    rig.fixture.frame(vec![turn(vec2(0.0, -10.0), egui::Modifiers::NONE)]);
    assert_eq!(rig.points(), vec![[10.0, 0.0], [11.0, 128.0], [239.0, 255.0]], "a wheel turn on the white slider");
    rig.drag_slider(BLACK_SLIDER, 20.0);
    assert_eq!(rig.points()[0], [7.0, 0.0], "a move of the black slider itself keeps the bound");
}

/// With and without the tone bars, a slider at either end of the input range lies wholly inside the graph, so nothing
/// beside the graph clips or covers it: without the bars, the plot's own inset still leaves room for the slider.
#[trial]
fn the_input_sliders_at_the_ends_stay_inside_the_graph() {
    for bars in [true, false] {
        let mut fixture = Fixture::new(move |ui| {
            let mut value = Curve::smooth(IDENTITY.to_vec());
            let _ = CurveEditor::new("Curve", Bind::bound(&mut value)).bars(bars).fields(false).input_sliders().show(ui);
        });
        fixture.room(room());
        fixture.settle();
        let graph = fixture.by_label("Curve").expect("the graph").rect;
        let black = fixture.by_label(BLACK_SLIDER).expect("the black slider").rect;
        let white = fixture.by_label(WHITE_SLIDER).expect("the white slider").rect;
        assert!(black.left() >= graph.left(), "bars {bars}: the black slider {black:?} starts inside the graph {graph:?}");
        assert!(white.right() <= graph.right(), "bars {bars}: the white slider {white:?} ends inside the graph {graph:?}");
    }
}

/// The input sliders add their row under the plot and leave the plot square, with and without the tone bars, also where
/// the theme's sliders are wider than the room round the plot and take some of its width.
#[trial]
fn the_input_sliders_leave_the_plot_square() {
    use craft_theme::AppSizes;
    use craft_ui::runtime::env::RootEnv;
    use std::sync::Arc;

    let wide_sliders: &[u8] = br#"{"all":{"size.handle.sm":32,"size.handle.md":32}}"#;
    for (bars, sizes) in [(true, None), (false, None), (true, Some(wide_sliders)), (false, Some(wide_sliders))] {
        let mut fixture = Fixture::new(move |ui| {
            let mut value = Curve::smooth(IDENTITY.to_vec());
            let _ = CurveEditor::new("Curve", Bind::bound(&mut value)).bars(bars).fields(false).input_sliders().show(ui);
        });
        if let Some(sizes) = sizes {
            let mut root = RootEnv::default();
            root.sizes = Arc::new(AppSizes::parse(sizes).expect("the sizes parse"));
            fixture.root(root);
        }
        fixture.room(room());
        fixture.settle();
        let black = fixture.by_label("Point 1 of 2").expect("the black end point").center();
        let white = fixture.by_label("Point 2 of 2").expect("the white end point").center();
        let (wide, tall) = (white.x - black.x, black.y - white.y);
        assert!((wide - tall).abs() < 0.5, "bars {bars}, wide sliders {}: the plot is {wide} wide and {tall} tall", sizes.is_some());
    }
}

/// Pencil mode has no end points to move: no sliders.
#[trial]
fn pencil_mode_shows_no_input_sliders() {
    let rig = rig_in(&IDENTITY, Setup { pencil: true, ..sliders_in(room()) });
    assert!(rig.fixture.by_label(BLACK_SLIDER).is_none());
    assert!(rig.fixture.by_label(WHITE_SLIDER).is_none());
}

/// Alt on the drag of an end point, by its slider or by the point, reports that end for the clipping display; the
/// report ends with the release and with Alt. An interior point and a drag without Alt report nothing.
#[trial]
fn alt_on_an_end_reports_it_until_the_release_or_alt_ends() {
    let mut rig = rig_in(&LIFTED, sliders_in(room()));
    let black = rig.slider(BLACK_SLIDER);
    rig.fixture.hold(egui::Modifiers::ALT);
    rig.fixture.frame(vec![moved(black)]);
    rig.fixture.frame(vec![press(black)]);
    rig.fixture.frame(vec![moved(black + vec2(6.0, 0.0))]);
    assert_eq!(rig.clipping.get(), Some(CurveEnd::Black), "the black slider");
    rig.fixture.hold(egui::Modifiers::NONE);
    rig.fixture.frame(vec![moved(black + vec2(8.0, 0.0))]);
    assert_eq!(rig.clipping.get(), None, "Alt released while dragging");
    rig.fixture.hold(egui::Modifiers::ALT);
    rig.fixture.frame(vec![moved(black + vec2(9.0, 0.0))]);
    assert_eq!(rig.clipping.get(), Some(CurveEnd::Black), "Alt held again");
    rig.fixture.frame(vec![release(black + vec2(9.0, 0.0))]);
    assert_eq!(rig.clipping.get(), None, "the pass of the release");
    rig.fixture.hold(egui::Modifiers::NONE);
    rig.fixture.idle(1);

    for (which, end) in [(2, Some(CurveEnd::White)), (0, Some(CurveEnd::Black)), (1, None)] {
        let q = rig.points()[which];
        let q = [q[0].max(3.0), q[1].max(3.0)];
        rig.fixture.hold(egui::Modifiers::ALT);
        rig.press_at(q);
        rig.move_to([q[0] - 3.0, q[1] - 3.0]);
        assert_eq!(rig.clipping.get(), end, "Alt-drag of the point at {q:?}");
        rig.release_at([q[0] - 3.0, q[1] - 3.0]);
        assert_eq!(rig.clipping.get(), None, "released at {q:?}");
        rig.fixture.hold(egui::Modifiers::NONE);
    }

    let white = rig.slider(WHITE_SLIDER);
    rig.fixture.frame(vec![moved(white)]);
    rig.fixture.frame(vec![press(white)]);
    rig.fixture.frame(vec![moved(white - vec2(6.0, 0.0))]);
    assert_eq!(rig.clipping.get(), None, "no Alt, no display");
    rig.fixture.frame(vec![release(white - vec2(6.0, 0.0))]);
}

/// Alt held on the press of an input slider reports its end from the press, before the pointer moves, and the report
/// ends with the release: an Alt-click shows the clipping display while the button is down, as Photoshop does.
#[trial]
fn alt_press_on_a_slider_reports_its_end_before_the_pointer_moves() {
    let mut rig = rig_in(&LIFTED, sliders_in(room()));
    for (name, end) in [(BLACK_SLIDER, CurveEnd::Black), (WHITE_SLIDER, CurveEnd::White)] {
        let at = rig.slider(name);
        rig.fixture.hold(egui::Modifiers::ALT);
        rig.fixture.frame(vec![moved(at)]);
        rig.fixture.frame(vec![press(at)]);
        assert_eq!(rig.clipping.get(), Some(end), "the press of the {name}");
        rig.fixture.frame(vec![]);
        assert_eq!(rig.clipping.get(), Some(end), "the {name} held still");
        rig.fixture.frame(vec![release(at)]);
        rig.fixture.idle(1);
        assert_eq!(rig.clipping.get(), None, "the {name} released");
        rig.fixture.hold(egui::Modifiers::NONE);
        rig.fixture.frame(vec![press(at)]);
        assert_eq!(rig.clipping.get(), None, "the {name} pressed without Alt");
        rig.fixture.frame(vec![release(at)]);
        rig.fixture.idle(1);
    }
}

/// With Show Clipping on, the press of an end, by its slider or its point, reports that end without Alt; an interior
/// point reports nothing.
#[trial]
fn show_clipping_reports_an_end_without_alt() {
    let mut rig = rig_in(&LIFTED, Setup { show_clipping: true, ..sliders_in(room()) });
    for (name, end) in [(BLACK_SLIDER, CurveEnd::Black), (WHITE_SLIDER, CurveEnd::White)] {
        let at = rig.slider(name);
        rig.fixture.frame(vec![moved(at)]);
        rig.fixture.frame(vec![press(at)]);
        assert_eq!(rig.clipping.get(), Some(end), "the press of the {name}");
        rig.fixture.frame(vec![release(at)]);
        rig.fixture.idle(1);
        assert_eq!(rig.clipping.get(), None, "the {name} released");
    }
    for (which, end) in [(0, Some(CurveEnd::Black)), (2, Some(CurveEnd::White)), (1, None)] {
        let q = rig.points()[which];
        let q = [q[0].max(3.0), q[1].max(3.0)];
        rig.press_at(q);
        assert_eq!(rig.clipping.get(), end, "the press of the point at {q:?}");
        rig.release_at(q);
    }
}

/// A mouse wheel turning `delta` points (a horizontal turn where `delta.x` is set), with `mods` held.
fn turn(delta: Vec2, mods: egui::Modifiers) -> egui::Event {
    egui::Event::MouseWheel {
        unit: egui::MouseWheelUnit::Point,
        delta,
        phase: egui::TouchPhase::Move,
        modifiers: mods,
        source: egui::MouseWheelSource::Wheel,
    }
}

/// Clicks the input slider at `at` without moving it: the sliders take the wheel once focused, as every value control
/// does, so a wheel over them does not steal the panel's scroll.
fn focus_sliders(rig: &mut Rig, at: Pos2) {
    rig.fixture.frame(vec![moved(at)]);
    rig.fixture.frame(vec![press(at)]);
    rig.fixture.frame(vec![release(at)]);
    rig.fixture.idle(1);
}

/// The wheel over the focused input sliders moves the end nearest the pointer by whole levels, whichever axis it turns
/// and with Alt held or not: on these sliders Alt is the clipping display, not the fine scale.
#[trial]
fn the_wheel_moves_the_end_nearest_the_pointer() {
    let mut rig = rig_in(&LIFTED, sliders_in(room()));
    let (black, white) = (rig.slider(BLACK_SLIDER), rig.slider(WHITE_SLIDER));
    let input = |rig: &Rig, i: usize| rig.points()[i][0];
    let last = rig.points().len() - 1;
    focus_sliders(&mut rig, white);
    rig.fixture.frame(vec![moved(white - vec2(6.0, 0.0))]);
    rig.fixture.frame(vec![turn(vec2(0.0, -10.0), egui::Modifiers::NONE)]);
    assert_eq!((input(&rig, 0), input(&rig, last)), (0.0, 254.0), "the white end, nearest the pointer, steps down");
    rig.fixture.hold(egui::Modifiers::ALT);
    rig.fixture.frame(vec![turn(vec2(0.0, -10.0), egui::Modifiers::ALT)]);
    assert_eq!(input(&rig, last), 253.0, "Alt held: a whole level");
    rig.fixture.frame(vec![turn(vec2(-10.0, 0.0), egui::Modifiers::ALT)]);
    assert_eq!(input(&rig, last), 252.0, "a horizontal turn, as Alt with a wheel may arrive");
    rig.fixture.hold(egui::Modifiers::NONE);
    rig.fixture.frame(vec![moved(black + vec2(6.0, 0.0))]);
    rig.fixture.frame(vec![turn(vec2(0.0, 10.0), egui::Modifiers::NONE)]);
    assert_eq!((input(&rig, 0), input(&rig, last)), (1.0, 252.0), "the black end, nearest the pointer now, steps up");
}

/// Alt held on the wheel over an input slider reports the end it moves while the wheel turns and for a moment after
/// its last turn; letting Alt go ends the report at once. Without Alt nothing reports.
#[trial]
fn alt_on_the_wheel_reports_the_end_it_moves() {
    let mut rig = rig_in(&LIFTED, sliders_in(room()));
    let white = rig.slider(WHITE_SLIDER);
    focus_sliders(&mut rig, white);
    rig.fixture.frame(vec![moved(white - vec2(6.0, 0.0))]);
    rig.fixture.frame(vec![turn(vec2(0.0, -10.0), egui::Modifiers::NONE)]);
    assert_eq!(rig.clipping.get(), None, "no Alt, no report");
    rig.fixture.hold(egui::Modifiers::ALT);
    rig.fixture.frame(vec![turn(vec2(0.0, -10.0), egui::Modifiers::ALT)]);
    assert_eq!(rig.clipping.get(), Some(CurveEnd::White), "the turn");
    rig.fixture.advance(0.2);
    rig.fixture.frame(vec![]);
    assert_eq!(rig.clipping.get(), Some(CurveEnd::White), "between turns");
    rig.fixture.advance(0.3);
    rig.fixture.frame(vec![]);
    assert_eq!(rig.clipping.get(), None, "the wheel stopped");
    rig.fixture.frame(vec![turn(vec2(0.0, -10.0), egui::Modifiers::ALT)]);
    assert_eq!(rig.clipping.get(), Some(CurveEnd::White), "turned again");
    rig.fixture.hold(egui::Modifiers::NONE);
    rig.fixture.frame(vec![]);
    assert_eq!(rig.clipping.get(), None, "Alt let go");
}

/// A wheel turn without Alt is not reported when Alt goes down a moment later, and a turn whose report Alt's release
/// ended is not reported again when Alt goes back down within the moment after it.
#[trial]
fn alt_after_the_wheel_reports_no_earlier_turn() {
    let mut rig = rig_in(&LIFTED, sliders_in(room()));
    let white = rig.slider(WHITE_SLIDER);
    focus_sliders(&mut rig, white);
    rig.fixture.frame(vec![moved(white - vec2(6.0, 0.0))]);
    rig.fixture.frame(vec![turn(vec2(0.0, -10.0), egui::Modifiers::NONE)]);
    rig.fixture.advance(0.1);
    rig.fixture.hold(egui::Modifiers::ALT);
    rig.fixture.frame(vec![]);
    assert_eq!(rig.clipping.get(), None, "Alt after a plain turn");
    rig.fixture.frame(vec![turn(vec2(0.0, -10.0), egui::Modifiers::ALT)]);
    assert_eq!(rig.clipping.get(), Some(CurveEnd::White), "the Alt turn");
    rig.fixture.hold(egui::Modifiers::NONE);
    rig.fixture.frame(vec![]);
    assert_eq!(rig.clipping.get(), None, "Alt let go");
    rig.fixture.advance(0.1);
    rig.fixture.hold(egui::Modifiers::ALT);
    rig.fixture.frame(vec![]);
    assert_eq!(rig.clipping.get(), None, "Alt down again without a turn");
}

/// A press ends the report of a wheel turn just before it: a press that takes or removes an interior point reports
/// nothing, and once a press of the other end is released the turn's end does not come back.
#[trial]
fn a_press_ends_the_report_of_an_earlier_wheel_turn() {
    let mut rig = rig_in(&LIFTED, Setup { show_clipping: true, ..sliders_in(room()) });
    let (black, white) = (rig.slider(BLACK_SLIDER), rig.slider(WHITE_SLIDER));
    // A press on the plot takes the focus the sliders need for the wheel, so each turn takes it back.
    let turn_white = |rig: &mut Rig| {
        focus_sliders(rig, white);
        rig.fixture.frame(vec![moved(white - vec2(6.0, 0.0))]);
        rig.fixture.frame(vec![turn(vec2(0.0, -10.0), egui::Modifiers::NONE)]);
        assert_eq!(rig.clipping.get(), Some(CurveEnd::White), "the turn");
    };
    turn_white(&mut rig);
    rig.press_at(LIFTED[1]);
    assert_eq!(rig.clipping.get(), None, "the press of the interior point");
    rig.release_at(LIFTED[1]);
    assert_eq!(rig.clipping.get(), None, "the interior point released");
    turn_white(&mut rig);
    rig.right_click_at(LIFTED[1]);
    assert_eq!(rig.points().len(), 2, "the right click removes the interior point");
    assert_eq!(rig.clipping.get(), None, "the press that removed the interior point");
    turn_white(&mut rig);
    rig.fixture.frame(vec![moved(black)]);
    rig.fixture.frame(vec![press(black)]);
    assert_eq!(rig.clipping.get(), Some(CurveEnd::Black), "the press of the black slider");
    rig.fixture.frame(vec![release(black)]);
    rig.fixture.idle(1);
    assert_eq!(rig.clipping.get(), None, "the black slider released");
    turn_white(&mut rig);
    let beside = pos2(rig.at([60.0, 0.0]).x, black.y);
    rig.fixture.frame(vec![moved(beside)]).frame(vec![press(beside)]).frame(vec![release(beside)]);
    rig.fixture.idle(1);
    assert_eq!(rig.points()[0][0], 60.0, "a tap beside the black slider moves it there");
    assert_eq!(rig.clipping.get(), None, "the tap beside the black slider");
}

/// With Show Clipping on, the wheel over an input slider reports the end it moves without Alt, until a moment after
/// its last turn.
#[trial]
fn show_clipping_reports_the_end_the_wheel_moves() {
    let mut rig = rig_in(&LIFTED, Setup { show_clipping: true, ..sliders_in(room()) });
    let black = rig.slider(BLACK_SLIDER);
    focus_sliders(&mut rig, black);
    rig.fixture.advance(0.5);
    rig.fixture.idle(1);
    assert_eq!(rig.clipping.get(), None, "the click ended");
    rig.fixture.frame(vec![moved(black + vec2(6.0, 0.0))]);
    rig.fixture.frame(vec![turn(vec2(0.0, 10.0), egui::Modifiers::NONE)]);
    assert_eq!(rig.clipping.get(), Some(CurveEnd::Black), "the turn");
    rig.fixture.advance(0.5);
    rig.fixture.frame(vec![]);
    assert_eq!(rig.clipping.get(), None, "the wheel stopped");
}

/// A graph wider or taller than square (its plot height set, its width the room's) maps levels on each axis on its
/// own: a press adds a point at the levels under it, a press within the pick radius of a point takes that point, and
/// the sliders sit under the end points and map along the plot's width.
#[trial]
fn a_graph_that_is_not_square_maps_each_axis_on_its_own() {
    let unit = style::tokens(Mode::Light, Contrast::Standard).size.plot.width;
    let reach = style::tokens(Mode::Light, Contrast::Standard).size.hit.target / 2.0;
    for (name, room, plot) in [("wide", Vec2::new(unit * 4.0, unit * 3.0), unit * 0.9), ("tall", Vec2::new(unit * 1.2, unit * 5.0), unit * 3.0)] {
        let mut rig = rig_in(&THREE, Setup { plot_height: Some(plot), ..sliders_in(room) });
        let (w, h) = (rig.scale.x * 255.0, -rig.scale.y * 255.0);
        let ratio = w / h;
        match name {
            "wide" => assert!(ratio > 1.5, "{name}: the plot is wider than tall, {w}×{h}"),
            _ => assert!(ratio < 0.67, "{name}: the plot is taller than wide, {w}×{h}"),
        }
        for (end, q) in [(BLACK_SLIDER, THREE[0]), (WHITE_SLIDER, THREE[2])] {
            let x = rig.slider(end).x;
            assert!((x - rig.at(q).x).abs() < 0.5, "{name}: the {end} slider at x {x} sits under its point at {:?}", rig.at(q));
        }
        // Inside the reach of the middle point, on the diagonal: the press takes that point and moves it.
        let near = rig.at(THREE[1]) + vec2(reach * 0.6, -reach * 0.6);
        rig.fixture.frame(vec![moved(near)]);
        rig.fixture.frame(vec![press(near)]);
        rig.fixture.frame(vec![moved(near + vec2(0.0, -20.0))]);
        rig.fixture.frame(vec![release(near + vec2(0.0, -20.0))]);
        rig.fixture.idle(1);
        assert_eq!(rig.points().len(), 3, "{name}: the press took the middle point, no new one");
        assert_eq!(rig.selected.get(), Some(1), "{name}");
        // Far from every point: a new point at exactly the levels under the press.
        rig.press_at([200.0, 60.0]);
        rig.release_at([200.0, 60.0]);
        assert!(rig.points().contains(&[200.0, 60.0]), "{name}: {:?}", rig.points());
        rig.drag_slider(BLACK_SLIDER, 30.0);
        assert_eq!(rig.points()[0][0], 30.0, "{name}: the black slider maps along the plot's width");
    }
}

/// A Curves panel sized to its room: the graph takes the height the room leaves under the panel's other rows and the
/// host's reserve, so a taller room makes a taller graph; a room too short for the least plot keeps the rows under the
/// graph inside the panel and the text after it below them (the room scrolls instead).
#[trial]
fn a_panel_sized_to_its_room_follows_its_height_and_never_overlaps() {
    use craft_imaging::ui::adjust::{CurvesPanel, ToneChannels, ToneCurves, ToneSpace};
    const AFTER: &str = "Below the panel";
    let channels = ToneChannels::of(ToneSpace::Rgb, false);
    let mut heights = Vec::new();
    for room in [120.0, 700.0, 900.0] {
        let curves = Rc::new(RefCell::new(ToneCurves::identity(&channels)));
        let (shared, list) = (curves.clone(), channels.clone());
        let mut fixture = Fixture::new(move |ui| {
            let mut value = shared.borrow().clone();
            let _ = CurvesPanel::new("Curves", Bind::bound(&mut value), list.clone()).fill_height(40.0).show(ui);
            craft_ui::contract::Show::show(craft_ui::display::Text::new(AFTER), ui);
        });
        fixture.room(Vec2::new(360.0, room));
        fixture.settle();
        let top = fixture.by_label("Point 2 of 2").expect("the white end point").center().y;
        let bottom = fixture.by_label("Point 1 of 2").expect("the black end point").center().y;
        let input = fixture.by_label("Input").expect("the Input field").rect;
        let after = fixture.texts().iter().find(|text| text.text == AFTER).expect("the text after the panel").rect;
        assert!(input.top() > bottom, "{room}: the fields sit under the graph");
        assert!(after.top() >= input.bottom(), "{room}: what follows sits under the panel: {after:?}, fields {input:?}");
        if room > 500.0 {
            assert!(
                (after.bottom() - (room - 40.0)).abs() < 41.0,
                "{room}: the panel fills the room less the reserve, the text ends at {}",
                after.bottom()
            );
        }
        heights.push(bottom - top);
    }
    assert!(heights[1] > heights[0] && heights[2] > heights[1] + 150.0, "the graph grows with the room: {heights:?}");
}

/// A panel opened in an idle window fills its room in the opening frame.
#[trial]
fn a_new_panel_fills_its_room_in_the_opening_frame() {
    use craft_imaging::ui::adjust::{CurvesPanel, ToneChannels, ToneCurves, ToneSpace};

    let open = Rc::new(Cell::new(false));
    let opened = Rc::clone(&open);
    let remaining = Rc::new(Cell::new(f32::INFINITY));
    let room_left = Rc::clone(&remaining);
    let mut fixture = Fixture::new(move |ui| {
        if opened.get() {
            let reserve = 40.0;
            let channels = ToneChannels::of(ToneSpace::Rgb, false);
            let curves = ToneCurves::identity(&channels);
            let bottom = ui.clip_rect().bottom() - reserve;
            let panel = CurvesPanel::new("Curves", Bind::given(curves), channels).fill_height(reserve).show(ui);
            room_left.set(bottom - panel.response.rect.bottom());
        }
    });
    fixture.room(Vec2::new(360.0, 700.0)).settle();
    open.set(true);
    fixture.frame(Vec::new());
    let left = remaining.get();
    assert!(left.abs() < 1.0, "the panel fills the room above the reserve, with {left} points left");
}
