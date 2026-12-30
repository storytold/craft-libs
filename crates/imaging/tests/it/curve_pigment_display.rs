//! Drives the Curves dialog's light-level and ink-percent views (PhotoCraft #14386).

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::sync::Arc;

use craft_behavior::Mixed;
use craft_host::{AppInfo, Host};
use craft_imaging::ui::adjust::{CurvesMode, CurvesPanel, ToneChannels, ToneCurves, ToneSpace};
use craft_imaging::ui::curve::Curve;
use craft_ui::contract::{Bind, Role};
use craft_ui::testing::pointer::{moved, press, release};
use craft_ui::testing::{Fixture, Target, trial};
use egui::{Key, Modifiers, Rect, Shape, pos2, vec2};

const LIGHT: &str = "Light (0-255)";
const INK: &str = "Pigment/Ink %";
const POINT: &str = "Point 2 of 3";

struct Rig {
    fixture: Fixture,
    curves: Rc<RefCell<ToneCurves>>,
    edits: Rc<Cell<usize>>,
}

impl Rig {
    fn new() -> Self {
        Self::with_field_levels(None)
    }

    fn with_field_levels(field_levels: Option<u32>) -> Self {
        let mut bins = [1; 256];
        bins[..128].fill(30);
        Self::with_point_and_bins(field_levels, [125.0, 126.0], bins)
    }

    fn with_point_and_bins(field_levels: Option<u32>, point: [f32; 2], bins: [u32; 256]) -> Self {
        let channels = ToneChannels::of(ToneSpace::Cmyk, false);
        let mut curves = ToneCurves::identity(&channels);
        curves.curves[0] = Curve::smooth(vec![[0.0, 0.0], point, [255.0, 255.0]]);
        let curves = Rc::new(RefCell::new(curves));
        let edits = Rc::new(Cell::new(0));
        let (bound, reported) = (Rc::clone(&curves), Rc::clone(&edits));
        let histograms = [bins];
        let mut fixture = Fixture::new(move |ui| {
            let mut curves = bound.borrow_mut();
            let mut panel = CurvesPanel::new("Curves", Bind::bound(&mut *curves), channels.clone()).histograms(&histograms);
            if let Some(top) = field_levels {
                panel = panel.field_levels(top);
            }
            let out = panel.show(ui);
            reported.set(reported.get() + out.edit.iter().count());
        });
        fixture.room(vec2(720.0, 720.0)).settle();
        Self { fixture, curves, edits }
    }

    fn click(&mut self, name: &str) {
        let target = self.fixture.by_label(name).unwrap_or_else(|| panic!("{name} is visible"));
        self.fixture.click(&target).settle();
    }

    fn radio(&self, name: &str) -> Target {
        self.fixture.by_role(Role::RADIO_BUTTON).into_iter().find(|item| self.fixture.tree().name_of(item.node) == Some(name)).expect(name)
    }

    fn checked(&self, name: &str) -> bool {
        self.fixture.tree().toggled_of(self.radio(name).node) == Some(Mixed::Same(true))
    }

    fn field(&self, label: &str) -> Target {
        self.fixture.by_role(Role::SPIN_BUTTON).into_iter().find(|item| self.fixture.tree().name_of(item.node) == Some(label)).expect(label)
    }

    fn field_value(&self, label: &str) -> f64 {
        self.fixture.tree().numeric_of(self.field(label).node).and_then(|number| number.value).expect("a numeric field")
    }

    fn enter(&mut self, label: &str, value: &str) {
        let field = self.field(label);
        self.fixture.click(&field).key(Key::A, Modifiers::COMMAND).type_text(value).key(Key::Enter, Modifiers::NONE).settle();
    }
}

#[trial]
fn switching_ink_units_with_the_keyboard_keeps_the_underlying_curve() {
    let mut rig = Rig::new();
    let opening = rig.curves.borrow().clone();
    assert!(rig.checked(LIGHT));
    rig.click(POINT);
    assert_eq!((rig.field_value("Input"), rig.field_value("Output")), (125.0, 126.0));

    rig.fixture.key(Key::Tab, Modifiers::SHIFT).settle();
    assert_eq!(rig.fixture.tree().focused_key(), rig.radio(LIGHT).node, "reverse Tab enters the radio group on its selected option");
    rig.fixture.key(Key::ArrowRight, Modifiers::NONE).settle();
    assert_eq!(rig.fixture.tree().focused_key(), rig.radio(INK).node);
    rig.fixture.key(Key::Space, Modifiers::NONE).settle();
    assert!(rig.checked(INK));
    assert_eq!((rig.field_value("Input"), rig.field_value("Output")), (51.0, 51.0));

    rig.fixture.key(Key::ArrowLeft, Modifiers::NONE).settle();
    assert_eq!(rig.fixture.tree().focused_key(), rig.radio(LIGHT).node);
    rig.fixture.key(Key::Space, Modifiers::NONE).settle();
    assert!(rig.checked(LIGHT));
    assert_eq!((rig.field_value("Input"), rig.field_value("Output")), (125.0, 126.0));
    assert_eq!(*rig.curves.borrow(), opening);
    assert_eq!(rig.edits.get(), 0, "display units do not publish a preview edit or undo event");
}

#[trial]
fn light_label_matches_the_host_field_scale() {
    for (locale, deep_light) in [("en-US", "Light (0-32,768)"), ("de-DE", "Light (0-32.768)")] {
        let mut rig = Rig::with_field_levels(Some(32768));
        let (i18n, problems) = craft_i18n::I18n::from_owned(std::iter::empty(), &[]);
        assert!(problems.is_empty(), "{problems:?}");
        i18n.set_format(craft_i18n::Format::from_tag(locale));
        rig.fixture.host(Arc::new(Host::builder(AppInfo { id: "trial", name: "Trial", version: "0" }).i18n(Arc::new(i18n)).build())).settle();

        let opening = rig.curves.borrow().clone();
        assert!(rig.checked(deep_light));
        rig.click(POINT);
        let fields = |rig: &Rig| (rig.field_value("Input"), rig.field_value("Output"));
        let deep_fields = ((125.0_f64 * 32768.0 / 255.0).round(), (126.0_f64 * 32768.0 / 255.0).round());
        assert_eq!(fields(&rig), deep_fields);

        rig.click(INK);
        assert!(rig.checked(INK));
        assert_eq!(fields(&rig), (51.0, 51.0));
        rig.click(deep_light);
        assert!(rig.checked(deep_light));
        assert_eq!(fields(&rig), deep_fields);
        assert_eq!(*rig.curves.borrow(), opening);
        assert_eq!(rig.edits.get(), 0, "changing display units emits no curve edit");
    }
}

#[trial]
fn ink_point_edits_clamp_and_report_the_integer_range() {
    let mut rig = Rig::new();
    rig.click(POINT);
    rig.click(INK);
    for (field, typed, kept, ends, expected) in [
        ("Input", "0", 2.0, "2 and 98", [250.0, 126.0]),
        ("Input", "100", 98.0, "2 and 98", [5.0, 126.0]),
        ("Output", "110", 100.0, "0 and 100", [5.0, 0.0]),
    ] {
        let field_node = rig.field(field).node;
        rig.enter(field, typed);
        let alerts = rig.fixture.by_role(Role::ALERT_DIALOG);
        let [alert] = alerts.as_slice() else { panic!("one alert for {field}") };
        let message = rig.fixture.tree().description_of(alert.node).unwrap_or_default();
        assert!(message.contains(&format!("An integer between {ends} is required.")), "{field}: {message}");
        rig.fixture.key(Key::Enter, Modifiers::NONE).settle();
        assert!(rig.fixture.by_role(Role::ALERT_DIALOG).is_empty());
        assert_eq!(rig.fixture.tree().focused_key(), field_node);
        assert_eq!(rig.field_value(field), kept);
        let point = rig.curves.borrow().curves[0].points().expect("point curve")[1];
        assert_eq!(point, expected, "{field}: each clamped percentage commits the corresponding whole levels");
    }
    let curves = rig.curves.borrow();
    let point = curves.curves[0].points().expect("point curve")[1];
    assert!((1.0 - point[0] / 255.0 - 0.98).abs() < 0.005 && point[1] == 0.0, "the clamped percentages update the curve in levels");
    assert_eq!(curves.mode, CurvesMode::Points);
}

/// The complete plot from the two unchanged endpoint values, regardless of which corner each occupies.
fn plot_rect(fixture: &Fixture) -> Rect {
    let first = fixture.by_label("Point 1 of 3").expect("first point").center();
    let last = fixture.by_label("Point 3 of 3").expect("last point").center();
    Rect::from_two_pos(first, last)
}

/// Whether the left and bottom ramps start with their lighter stop, and which half carries the histogram's taller bins.
fn plot_directions(fixture: &mut Fixture) -> (bool, bool, bool) {
    let plot = plot_rect(fixture);
    let shapes = fixture.frame_shapes();
    let meshes: Vec<_> = shapes.iter().filter_map(|shape| if let Shape::Mesh(mesh) = shape { Some(mesh) } else { None }).collect();
    let close = |a: f32, b: f32| (a - b).abs() < 2.0;
    let ramp = |vertical: bool| {
        let mesh = meshes
            .iter()
            .find(|mesh| {
                let rect = mesh.calc_bounds();
                if vertical {
                    rect.right() < plot.left() && close(rect.top(), plot.top()) && close(rect.bottom(), plot.bottom())
                } else {
                    rect.top() > plot.bottom() && close(rect.left(), plot.left()) && close(rect.right(), plot.right())
                }
            })
            .expect("a tone-ramp mesh");
        let extent = |start: bool| {
            let bounds = mesh.calc_bounds();
            let vertex = mesh
                .vertices
                .iter()
                .find(|v| {
                    if vertical {
                        close(v.pos.y, if start { bounds.bottom() } else { bounds.top() })
                    } else {
                        close(v.pos.x, if start { bounds.left() } else { bounds.right() })
                    }
                })
                .expect("a vertex at the end of the ramp");
            let [r, g, b, _] = vertex.color.to_array();
            u32::from(r) + u32::from(g) + u32::from(b)
        };
        extent(true) > extent(false)
    };
    let histogram = meshes
        .iter()
        .filter(|mesh| plot.expand(2.0).contains_rect(mesh.calc_bounds()))
        .max_by_key(|mesh| mesh.vertices.len())
        .expect("histogram mesh");
    let peak = |left: bool| {
        histogram.vertices.iter().filter(|v| (v.pos.x < plot.center().x) == left).map(|v| plot.bottom() - v.pos.y).fold(0.0f32, f32::max)
    };
    (ramp(false), ramp(true), peak(true) > peak(false))
}

#[trial]
fn ink_reverses_each_ramp_the_histogram_and_both_axes() {
    let mut rig = Rig::new();
    let opening = rig.curves.borrow().clone();
    let plot = plot_rect(&rig.fixture);
    assert_eq!(plot_directions(&mut rig.fixture), (false, false, true));
    assert_eq!(rig.fixture.by_label("Point 1 of 3").expect("first point").center(), plot.left_bottom());
    rig.click(INK);
    let ink_plot = plot_rect(&rig.fixture);
    assert_eq!(plot_directions(&mut rig.fixture), (true, true, false));
    assert_eq!(rig.fixture.by_label("Point 1 of 3").expect("first point").center(), ink_plot.right_top());
    assert_eq!(rig.fixture.by_label("Point 3 of 3").expect("last point").center(), ink_plot.left_bottom());
    assert_eq!(*rig.curves.borrow(), opening);
    assert_eq!(rig.edits.get(), 0);
}

#[trial]
fn ink_plot_aligns_the_level_64_point_with_its_histogram_bin_and_edits_in_levels() {
    let mut bins = [0; 256];
    bins[64] = 100;
    let mut rig = Rig::with_point_and_bins(None, [64.0, 191.0], bins);
    let opening = rig.curves.borrow().clone();
    rig.click(INK);

    let plot = plot_rect(&rig.fixture);
    let at = |input: f32, output: f32| pos2(plot.left() + input * plot.width(), plot.bottom() - output * plot.height());
    let expected = at(191.0 / 255.0, 64.0 / 255.0);
    let point = rig.fixture.by_label(POINT).expect("known point");
    let actual = point.center();
    assert!(actual.distance(expected) < 2.0, "64 brightness plots at 75% ink: {actual:?}, expected {expected:?}");
    assert_eq!(rig.fixture.tree().description_of(point.node).as_deref(), Some("Input 75%, Output 25%"));

    let shapes = rig.fixture.frame_shapes();
    let histogram = shapes
        .iter()
        .filter_map(|shape| if let Shape::Mesh(mesh) = shape { Some(mesh) } else { None })
        .filter(|mesh| plot.expand(2.0).contains_rect(mesh.calc_bounds()))
        .max_by_key(|mesh| mesh.vertices.len())
        .expect("histogram mesh");
    let peak = histogram.vertices.iter().min_by(|a, b| a.pos.y.total_cmp(&b.pos.y)).expect("histogram peak");
    assert!(peak.pos.y < plot.center().y, "the isolated level 64 bin is visible");
    assert!((peak.pos.x - actual.x).abs() < 2.0, "the mirrored histogram bin aligns with the known-level point");
    assert!(
        shapes.iter().any(|shape| matches!(shape, Shape::Path(path) if path.points.len() == 256
        && path.points[64].distance(actual) < 2.0)),
        "the sampled curve passes through the point"
    );

    rig.fixture.frame(vec![moved(expected)]).frame(vec![press(expected)]).frame(vec![release(expected)]).settle();
    assert_eq!((rig.field_value("Input"), rig.field_value("Output")), (75.0, 25.0));
    assert_eq!(*rig.curves.borrow(), opening, "clicking the projected point selects it without editing");
    assert_eq!(rig.edits.get(), 0);
    rig.fixture.key(Key::ArrowRight, Modifiers::SHIFT).key(Key::ArrowUp, Modifiers::SHIFT).settle();
    assert_eq!(rig.curves.borrow().curves[0].points().expect("points")[1], [54.0, 181.0], "arrows move right and up in ink coordinates");

    let start = rig.fixture.by_label(POINT).expect("nudged point").center();
    let end = start + vec2(plot.width() * 13.0 / 255.0, -plot.height() * 28.0 / 255.0);
    rig.fixture.frame(vec![moved(start)]).frame(vec![press(start)]).frame(vec![moved(end)]).frame(vec![release(end)]).settle();
    let points = rig.curves.borrow().curves[0].points().expect("points").to_vec();
    assert_eq!(points, [[0.0, 0.0], [41.0, 153.0], [255.0, 255.0]], "dragging changes the levels, not their storage order");
    assert_eq!((rig.field_value("Input"), rig.field_value("Output")), (84.0, 40.0));
    rig.click(LIGHT);
    assert_eq!((rig.field_value("Input"), rig.field_value("Output")), (41.0, 153.0));
}
