//! The Curves Input and Output in another level range (`field_levels`): a 16-bit document shows and takes 0..=32768
//! over the curve's 0..=255, in the fields, the points' accessible values and the readout (photocraft#4657).

use craft_behavior::{EditEvent, Mixed};
use craft_imaging::ui::adjust::{AdjustContext, CurvesMode, CurvesPanel, ToneChannels, ToneCurves, ToneSpace};
use craft_imaging::ui::curve::Curve;
use craft_theme::{Contrast, Mode};
use craft_ui::contract::{Bind, Role};
use craft_ui::testing::access::name;
use craft_ui::testing::pointer::{moved, press, release, wheel_lines};
use craft_ui::testing::{Fixture, style, trial};
use egui::{Event, Key, Modifiers, Pos2, Vec2, pos2, vec2};
use std::cell::{Cell, RefCell};
use std::rc::Rc;

const POINTS: [[f32; 2]; 3] = [[0.0, 0.0], [128.0, 64.0], [255.0, 255.0]];
/// The top of a 16-bit document's values.
const DEEP: u32 = 32768;
/// One curve level in 16-bit values.
const PER_LEVEL: f64 = DEEP as f64 / 255.0;

fn room() -> Vec2 {
    let unit = style::tokens(Mode::Light, Contrast::Standard).size.plot.width;
    Vec2::new(unit * 5.0, unit * 7.0)
}

/// The number in `text`, whatever digit groups it carries.
fn number(text: &str) -> f64 {
    let digits: String = text.chars().filter(char::is_ascii_digit).collect();
    digits.parse().unwrap_or_else(|_| panic!("a number in {text:?}"))
}

fn key_press(key: Key) -> Event {
    Event::Key { key, physical_key: None, pressed: true, repeat: false, modifiers: Modifiers::NONE }
}

struct Rig {
    fixture: Fixture,
    value: Rc<RefCell<ToneCurves>>,
    selected: Rc<Cell<Option<usize>>>,
    edits: Rc<RefCell<Vec<EditEvent<ToneCurves>>>>,
    origin: Pos2,
    scale: Vec2,
}

impl Rig {
    /// The Curves dialog's panel over the RGB curve through `POINTS`, its fields in `0..=field_levels` when given.
    fn new(field_levels: Option<u32>) -> Rig {
        let channels = ToneChannels::of(ToneSpace::Rgb, false);
        let mut curves = vec![Curve::identity(255.0); channels.len()];
        curves[0] = Curve::smooth(POINTS.to_vec());
        let value = Rc::new(RefCell::new(ToneCurves::new(curves, CurvesMode::Points)));
        let selected = Rc::new(Cell::new(None));
        let edits = Rc::new(RefCell::new(Vec::new()));
        let (v, s, e) = (value.clone(), selected.clone(), edits.clone());
        let mut fixture = Fixture::new(move |ui| {
            let mut tone = v.borrow().clone();
            let mut panel = CurvesPanel::new("Curves", Bind::bound(&mut tone), channels.clone()).context(AdjustContext::dialog(true));
            if let Some(top) = field_levels {
                panel = panel.field_levels(top);
            }
            let out = panel.show(ui);
            s.set(out.selected);
            e.borrow_mut().extend(out.edit.iter().cloned());
            *v.borrow_mut() = tone;
        });
        fixture.room(room());
        fixture.settle();
        let a = fixture.by_label("Point 1 of 3").expect("the first point").center();
        let b = fixture.by_label("Point 3 of 3").expect("the last point").center();
        let (p, q) = (POINTS[0], POINTS[2]);
        let scale = vec2((b.x - a.x) / (q[0] - p[0]), (b.y - a.y) / (q[1] - p[1]));
        let origin = pos2(a.x - p[0] * scale.x, a.y - p[1] * scale.y);
        Rig { fixture, value, selected, edits, origin, scale }
    }

    fn at(&self, q: [f32; 2]) -> Pos2 {
        pos2(self.origin.x + q[0] * self.scale.x, self.origin.y + q[1] * self.scale.y)
    }

    fn hover(&mut self, q: [f32; 2]) {
        self.fixture.frame(vec![moved(self.at(q))]);
        self.fixture.idle(1);
    }

    fn click(&mut self, q: [f32; 2]) {
        let pos = self.at(q);
        self.fixture.frame(vec![moved(pos)]);
        self.fixture.frame(vec![press(pos)]);
        self.fixture.frame(vec![release(pos)]);
        self.fixture.idle(1);
    }

    /// The middle point, selected with a click on it.
    fn select_middle(&mut self) {
        self.click(POINTS[1]);
        assert_eq!(self.selected.get(), Some(1), "a click on the middle point selects it");
    }

    /// The middle point of the RGB curve as the panel wrote it.
    fn middle(&self) -> [f32; 2] {
        self.value.borrow().curves[0].points().and_then(|points| points.get(1).copied()).expect("the middle point")
    }

    /// Where each finished edit took the middle point's output from, and where to.
    fn output_changes(&self) -> Vec<(f32, f32)> {
        let output = |curves: &ToneCurves| curves.curves[0].points().and_then(|points| points.get(1)).map(|point| point[1]);
        let change = |event: &EditEvent<ToneCurves>| match event {
            EditEvent::Set { before: Mixed::Same(before), after, .. } | EditEvent::Commit { before: Mixed::Same(before), after, .. } => {
                output(before).zip(output(after))
            }
            _ => None,
        };
        self.edits.borrow().iter().filter_map(change).collect()
    }

    /// The value of the editable field named `label`.
    fn field(&self, label: &str) -> f64 {
        let tree = self.fixture.tree();
        let key = tree
            .keys()
            .into_iter()
            .find(|&key| name(tree, key) == Some(label) && tree.role_of(key) != Some(Role::LABEL) && tree.value_of(key).is_some())
            .unwrap_or_else(|| panic!("the {label} field"));
        number(tree.value_of(key).unwrap_or_default())
    }

    /// The readout named `label`, while no point is selected and the pointer is over the graph.
    fn reading(&self, label: &str) -> f64 {
        let tree = self.fixture.tree();
        let text = tree
            .keys()
            .into_iter()
            .filter(|&key| name(tree, key) == Some(label) && tree.role_of(key) == Some(Role::LABEL))
            .filter_map(|key| tree.value_of(key))
            .find(|&value| value != label)
            .unwrap_or_else(|| panic!("the {label} readout"));
        number(text)
    }

    /// The input and output of point `i` (from 1) as its accessible value reads them.
    fn point_value(&self, i: usize) -> [f64; 2] {
        let point = self.fixture.by_label(&format!("Point {i} of 3")).unwrap_or_else(|| panic!("point {i}"));
        let text = self.fixture.tree().description_of(point.node).unwrap_or_else(|| panic!("point {i}'s value"));
        let (input, output) = text.split_once(", Output ").unwrap_or_else(|| panic!("an input and an output in {text:?}"));
        [number(input), number(output)]
    }

    /// Replaces the text of the field named `label` with `text` and leaves it with Tab.
    fn type_into(&mut self, label: &str, text: &str) {
        let field = self.fixture.by_label(label).unwrap_or_else(|| panic!("the {label} field"));
        self.fixture.click(&field).settle();
        // Tab commits the field; Enter would answer the dialog.
        self.fixture.key(Key::A, Modifiers::COMMAND).type_text(text);
        self.fixture.key(Key::Tab, Modifiers::NONE).settle();
    }

    /// Presses `key` `times` in the field named `label`, then leaves it with Tab.
    fn step(&mut self, label: &str, key: Key, times: usize) {
        let field = self.fixture.by_label(label).unwrap_or_else(|| panic!("the {label} field"));
        self.fixture.click(&field).settle();
        for _ in 0..times {
            self.fixture.key(key, Modifiers::NONE).settle();
        }
        self.fixture.key(Key::Tab, Modifiers::NONE).settle();
    }
}

/// The selected point's Input and Output, and every point's accessible value, read the 8-bit panel's levels in 16-bit
/// values: within half a value of the level times 32768 / 255, the top level at the top.
#[trial]
fn the_fields_and_the_point_values_read_in_the_field_levels() {
    let mut eight = Rig::new(None);
    let mut deep = Rig::new(Some(DEEP));
    eight.select_middle();
    deep.select_middle();
    for label in ["Input", "Output"] {
        let (level, shown) = (eight.field(label), deep.field(label));
        assert!((shown - level * PER_LEVEL).abs() <= 0.5, "{label}: level {level} reads {shown} in 16-bit values");
    }
    for i in 1..=3 {
        let (levels, shown) = (eight.point_value(i), deep.point_value(i));
        for (level, value) in levels.into_iter().zip(shown) {
            assert!((value - level * PER_LEVEL).abs() <= 0.5, "point {i}: {levels:?} reads {shown:?} in 16-bit values");
        }
    }
    assert_eq!(deep.point_value(3), [f64::from(DEEP); 2], "the top level reads the top of the field levels");
}

/// A typed 16-bit value moves the point to the nearest level of the curve, and the top value to the top level.
#[trial]
fn a_typed_field_level_moves_the_point_to_the_nearest_curve_level() {
    let mut rig = Rig::new(Some(DEEP));
    rig.select_middle();
    rig.type_into("Input", "24576");
    let moved = rig.middle();
    assert!((f64::from(moved[0]) - 24576.0 / PER_LEVEL).abs() <= 0.5, "Input 24576 is three quarters of the way: {moved:?}");
    assert_eq!(moved[1], POINTS[1][1], "the output stays");
    assert!((rig.field("Input") - f64::from(moved[0]) * PER_LEVEL).abs() <= 0.5, "the field reads the level it went to");

    rig.type_into("Output", &DEEP.to_string());
    assert_eq!(rig.middle(), [moved[0], 255.0], "the top of the field levels is the top level");
}

/// An arrow press in a 16-bit field moves the point one level of the curve, though one 16-bit value is finer than a
/// level.
#[trial]
fn an_arrow_press_in_a_field_moves_the_point_one_level() {
    let mut rig = Rig::new(Some(DEEP));
    rig.select_middle();
    let before = rig.middle();
    rig.step("Input", Key::ArrowUp, 1);
    assert_eq!(rig.middle(), [before[0] + 1.0, before[1]], "Up moves the input one level up");
    rig.step("Input", Key::ArrowDown, 2);
    assert_eq!(rig.middle(), [before[0] - 1.0, before[1]], "Down twice moves it two levels down");
}

/// With no point selected, the readout under the pointer reads the 8-bit panel's levels in 16-bit values.
#[trial]
fn the_readout_reads_in_the_field_levels() {
    let mut eight = Rig::new(None);
    let mut deep = Rig::new(Some(DEEP));
    eight.hover([64.0, 200.0]);
    deep.hover([64.0, 200.0]);
    assert_eq!(deep.selected.get(), None);
    for label in ["Input", "Output"] {
        let (level, shown) = (eight.reading(label), deep.reading(label));
        assert!((shown - level * PER_LEVEL).abs() <= 0.5, "{label}: level {level} reads {shown} in 16-bit values");
    }
}

/// The host changes the curves while the wheel turns a point's Output, as an undo does: the edit ends and the host's
/// curves stay.
#[trial]
fn a_host_change_during_a_wheel_edit_is_not_taken_back() {
    let mut rig = Rig::new(None);
    rig.select_middle();
    let field = rig.fixture.by_label("Output").expect("the Output field");
    rig.fixture.click(&field).settle();
    rig.fixture.frame(vec![wheel_lines(1.0)]);
    assert_eq!(rig.middle(), [128.0, 65.0], "the wheel edit runs");

    let mut undone = rig.value.borrow().clone();
    undone.curves[0] = Curve::smooth(vec![POINTS[0], [128.0, 200.0], POINTS[2]]);
    *rig.value.borrow_mut() = undone.clone();
    rig.fixture.idle(2);
    assert_eq!(*rig.value.borrow(), undone);
}

/// A step in the pass that commits a typed Output starts from the typed one, so that undoing the step returns to it.
/// 16-bit values need no Enter for it: the step itself commits the number.
#[trial]
fn a_step_in_the_pass_of_a_typed_number_starts_from_the_typed_level() {
    let (enter, up) = (key_press(Key::Enter), key_press(Key::ArrowUp));
    let cases = [
        ("16-bit, Up", Some(DEEP), vec![up.clone()]),
        ("16-bit, wheel", Some(DEEP), vec![wheel_lines(1.0)]),
        ("16-bit, Enter and Up", Some(DEEP), vec![enter.clone(), up.clone()]),
        ("levels, Enter and Up", None, vec![enter.clone(), up]),
        ("levels, Enter and wheel", None, vec![enter, wheel_lines(1.0)]),
    ];
    for (name, field_levels, then) in cases {
        let mut rig = Rig::new(field_levels);
        rig.select_middle();
        let field = rig.fixture.by_label("Output").expect("the Output field");
        rig.fixture.click(&field).settle();
        let typed = (100.0 * field_levels.map_or(1.0, |_| PER_LEVEL)).round();
        rig.fixture.key(Key::A, Modifiers::COMMAND).type_text(&typed.to_string()).settle();
        rig.fixture.frame(then).settle().advance(3.0).settle();
        assert_eq!(rig.output_changes(), [(64.0, 100.0), (100.0, 101.0)], "{name}: {:?}", rig.edits.borrow());
        assert_eq!(rig.middle(), [128.0, 101.0], "{name}");
    }
}
