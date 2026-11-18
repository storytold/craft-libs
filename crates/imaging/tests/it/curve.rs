//! The curve editor: pointer and key editing of the points, the fields, the pencil, the corners and the AccessKit
//! nodes, driven through the editor as a host would show it.

use craft_behavior::EditEvent;
use craft_imaging::ui::ChannelColor;
use craft_imaging::ui::curve::{Curve, CurveChannel, CurveEditor};
use craft_theme::{Contrast, Mode};
use craft_ui::contract::Bind;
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
}

impl Default for Setup {
    fn default() -> Self {
        Setup { room: room(), input_sliders: false, plot_height: None, pencil: false, point_keys: false }
    }
}

/// The setup of the Curves adjustment: input sliders, in a room of `room`.
fn sliders_in(room: Vec2) -> Setup {
    Setup { room, input_sliders: true, plot_height: None, pencil: false, point_keys: false }
}

fn rig_in(points: &[[f32; 2]], setup: Setup) -> Rig {
    let curve = Curve::smooth(points.to_vec());
    let shared = Rc::new(RefCell::new(curve.clone()));
    let selected = Rc::new(Cell::new(None));
    let kinds = Rc::new(RefCell::new(Vec::new()));
    let app_keys = Rc::new(RefCell::new(Vec::new()));
    let (c, s, k, a) = (shared.clone(), selected.clone(), kinds.clone(), app_keys.clone());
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
    fixture.room(setup.room);
    fixture.settle();
    let mut rig = Rig { fixture, curve: shared, selected, kinds, app_keys, origin: Pos2::ZERO, scale: Vec2::ZERO };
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

/// Pencil mode has no end points to move: no sliders.
#[trial]
fn pencil_mode_shows_no_input_sliders() {
    let rig = rig_in(&IDENTITY, Setup { pencil: true, ..sliders_in(room()) });
    assert!(rig.fixture.by_label(BLACK_SLIDER).is_none());
    assert!(rig.fixture.by_label(WHITE_SLIDER).is_none());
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
