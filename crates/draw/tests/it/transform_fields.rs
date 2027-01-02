//! The transform fields and the transform bar: the box maths behind each field, typed values, gestures and the bar's
//! members.

use craft_behavior::geometry::quad::BoxState;
use craft_behavior::kurbo::{Point, Rect, Size, Vec2};
use craft_behavior::{Anchor9, CancelReason, EditEvent, GESTURE_GAP, Mixed, RulerUnits, Ticks};
use craft_draw::ui::transform::{FieldArrangement, SizeUnit, TransformField, TransformFields, TransformGroups, TransformRow, TransformSource};
use craft_ui::canvas::{CanvasRulers, RulerText};
use craft_ui::contract::{Bind, Entry, Role};
use craft_ui::runtime::env::UnitKind;
use craft_ui::testing::input::key_press;
use craft_ui::testing::pointer::{moved, wheel_lines};
use craft_ui::testing::{Fixture, Target, pointer, trial};
use egui::{Key, Modifiers};
use std::cell::RefCell;
use std::rc::Rc;

/// The box before the transform, in document units.
const START: Rect = Rect::new(0.0, 0.0, 200.0, 100.0);

struct Host {
    row: TransformRow,
    linked: bool,
    enabled: bool,
    relative: bool,
    bar: bool,
    hidden: bool,
    edit_target: Option<usize>,
    events: Vec<EditEvent<TransformRow>>,
    sources: Vec<TransformSource>,
    submitted: Vec<(TransformField, craft_keymap::Mods)>,
}

struct Config {
    /// The box before the transform.
    start: Rect,
    linked: bool,
    bar: bool,
    size_unit: SizeUnit,
    rulers: Option<CanvasRulers>,
    groups: TransformGroups,
    document: Option<Size>,
    relative: bool,
    length_decimals: Option<fn(UnitKind) -> usize>,
    length_steps: Option<fn(UnitKind) -> f64>,
    bare_lengths: Option<fn(UnitKind) -> Option<UnitKind>>,
    /// Whether the app keeps the whole row the fields leave, or its box and V skew only.
    keeps_row: bool,
}

struct Harness {
    fixture: Fixture,
    host: Rc<RefCell<Host>>,
}

fn plain() -> Config {
    Config {
        start: START,
        linked: true,
        bar: false,
        size_unit: SizeUnit::default(),
        rulers: None,
        groups: TransformGroups::ALL,
        document: None,
        relative: false,
        length_decimals: None,
        length_steps: None,
        bare_lengths: None,
        keeps_row: false,
    }
}

fn harness_of(row: TransformRow, config: Config) -> Harness {
    let host = Rc::new(RefCell::new(Host {
        row,
        linked: config.linked,
        enabled: true,
        relative: config.relative,
        bar: config.bar,
        hidden: false,
        edit_target: None,
        events: Vec::new(),
        sources: Vec::new(),
        submitted: Vec::new(),
    }));
    let shown = Rc::clone(&host);
    let mut fixture = Fixture::new(move |ui| {
        let mut host = shown.borrow_mut();
        let Host { row, linked, enabled, relative, bar, hidden, edit_target, events, sources, submitted } = &mut *host;
        if *hidden {
            return;
        }
        let mut fields = TransformFields::new("Transform", Bind::bound(&mut *row), config.start, Bind::bound(linked))
            .size_unit(config.size_unit.clone())
            .enabled(*enabled);
        if *bar {
            fields = fields.bar().groups(config.groups);
        }
        if let Some(target) = *edit_target {
            fields = fields.edit_target(target);
        }
        if let Some(rulers) = config.rulers {
            fields = fields.rulers(rulers);
        }
        if let Some(document) = config.document {
            fields = fields.document(document);
        }
        if config.relative {
            fields = fields.relative(Bind::bound(relative));
        }
        if let Some(rule) = config.length_decimals {
            fields = fields.length_decimals(rule);
        }
        if let Some(rule) = config.length_steps {
            fields = fields.length_steps(rule);
        }
        if let Some(rule) = config.bare_lengths {
            fields = fields.bare_lengths(rule);
        }
        let output = fields.show(ui);
        events.extend(output.events);
        sources.extend(output.sources);
        submitted.extend(output.submitted);
        if !config.keeps_row {
            let typed = row.typed;
            *row = TransformRow::new(row.state, row.skew_v);
            row.typed = typed;
        }
    });
    fixture.settle();
    Harness { fixture, host }
}

fn harness() -> Harness {
    harness_of(TransformRow::new(BoxState::from_rect(START), 0.0), plain())
}

impl Harness {
    fn row(&self) -> TransformRow {
        self.host.borrow().row
    }

    fn parts(&self) -> craft_behavior::geometry::quad::Parts {
        let row = self.row();
        row.state.parts(START, row.skew_v)
    }

    fn target(&self, label: &str) -> Target {
        self.fixture.by_label(label).unwrap_or_else(|| panic!("the fields show {label}"))
    }

    /// Replaces the text of the field named `label` with `text` and commits it with Enter.
    fn type_into(&mut self, label: &str, text: &str) {
        let field = self.target(label);
        self.fixture.click(&field);
        self.fixture.key(Key::A, Modifiers::COMMAND);
        self.fixture.type_text(text);
        self.fixture.key(Key::Enter, Modifiers::NONE);
        self.fixture.idle(3);
    }
}

/// Hostile text: a negative width flips the box, a huge one stops at the limit, zero collapses it without a
/// non-finite value.
#[trial]
fn hostile_typed_lengths_flip_clamp_or_collapse() {
    let mut h = harness();
    h.type_into("Width", "-50");
    assert!(h.parts().w < 0.0, "{:?}", h.parts());
    h.type_into("Width", "99999999999");
    assert!(h.parts().w.is_finite() && h.parts().w.abs() <= 10_000.0 + 1e-6, "{:?}", h.parts());
    h.type_into("Width", "0");
    let row = h.row();
    assert!(row.state.quad.iter().all(|p| p.x.is_finite() && p.y.is_finite()), "{row:?}");
}

/// Only the angle and the skews mark the row's reading as typed. Both sides made negative turn the angle by half without
/// anyone typing an angle.
#[trial]
fn only_an_angle_or_a_skew_marks_the_reading_as_typed() {
    let mut h = harness();
    h.host.borrow_mut().linked = false;
    let angle = h.parts().angle;
    h.type_into("Width", "-50");
    h.type_into("Height", "-50");
    assert!((h.parts().angle - angle).abs() > 90.0, "the sizes turned the angle: {:?}", h.parts());
    h.type_into("X position", "30");
    assert!(!h.row().typed);
    for field in ["Angle", "Horizontal skew", "Vertical skew"] {
        let mut h = harness();
        h.type_into(field, "10");
        assert!(h.row().typed, "{field}");
        h.type_into("Width", "50");
        assert!(h.row().typed, "a size after {field}");
    }
}

/// The length of a straight line typed in W (H for an upright one) scales it about the reference point, with the link
/// on or off, also while the box is turned from its start box. A length typed for the side it lacks leaves it as it is.
#[trial]
fn a_length_typed_for_a_straight_line_scales_it_about_the_reference_point() {
    let level = Rect::new(20.0, 40.0, 220.0, 40.0);
    let upright = Rect::new(20.0, 40.0, 20.0, 240.0);
    let px = RulerText::new(RulerUnits::pixels(), UnitKind::Pixels);
    for (start, typed, lacking, turn) in
        [(level, "Width", "Height", 0.0), (upright, "Height", "Width", 0.0), (level, "Width", "Height", std::f64::consts::FRAC_PI_6)]
    {
        for (anchor, linked) in [
            (Anchor9::TopLeft, true),
            (Anchor9::Centre, true),
            (Anchor9::BottomRight, true),
            (Anchor9::TopLeft, false),
            (Anchor9::BottomRight, false),
        ] {
            let state = BoxState::from_rect(start).turned_about_pivot(turn);
            let state = BoxState::new(state.quad, state.point_at(anchor));
            let config = Config { start, linked, size_unit: SizeUnit::length(px, px), ..plain() };
            let mut h = harness_of(TransformRow::new(state, 0.0), config);
            h.type_into(lacking, "50");
            assert_eq!(h.row().state, state, "{lacking} has nothing to scale");
            h.type_into(typed, "50");
            let got = h.row().state;
            let quarter = |q: Point| state.pivot + (q - state.pivot) * 0.25;
            assert!(got.quad.iter().zip(&state.quad).all(|(g, q)| g.distance(quarter(*q)) < 1e-6), "{typed} {anchor:?} linked {linked}: {got:?}");
            assert_eq!(got.pivot, state.pivot);
            // The start box stays as it was, so the field reads the new length: typing it again changes nothing.
            h.type_into(typed, "50");
            let again = h.row().state;
            assert!(again.quad.iter().zip(&got.quad).all(|(a, g)| a.distance(*g) < 1e-6), "{typed} reads the length typed: {again:?}");
        }
    }
}

/// The side a line lacks sets no limit on the linked one, so a line made very short grows back past its first length.
#[trial]
fn a_linked_line_made_very_short_grows_to_the_length_typed() {
    let level = Rect::new(20.0, 40.0, 220.0, 40.0);
    let short = BoxState::from_rect(level).scaled_about_pivot(1e-4, 1.0);
    let mut h = harness_of(TransformRow::new(short, 0.0), Config { start: level, ..plain() });
    h.type_into("Width", "200");
    let got = h.row().state;
    assert!((got.quad[0].distance(got.quad[1]) - 400.0).abs() < 1e-6, "{got:?}");
}

/// A straight line typed down to a length of 0 is a point, and takes the next length typed in the direction it had, with
/// the link on or off.
#[trial]
fn a_straight_line_typed_to_zero_takes_the_next_length() {
    let level = Rect::new(20.0, 40.0, 220.0, 40.0);
    let upright = Rect::new(20.0, 40.0, 20.0, 240.0);
    let px = RulerText::new(RulerUnits::pixels(), UnitKind::Pixels);
    for (start, typed, lacking) in [(level, "Width", "Height"), (upright, "Height", "Width")] {
        for linked in [true, false] {
            let state = BoxState::from_rect(start).turned_about_pivot(std::f64::consts::FRAC_PI_6);
            let config = Config { start, linked, size_unit: SizeUnit::length(px, px), ..plain() };
            let mut h = harness_of(TransformRow::new(state, 0.0), config);
            h.type_into(typed, "0");
            assert!(h.row().state.quad.iter().all(|q| q.distance(state.pivot) < 1e-6), "{typed} linked {linked}: {:?}", h.row());
            h.type_into(lacking, "50");
            assert!(h.row().state.quad.iter().all(|q| q.distance(state.pivot) < 1e-6), "{lacking} opens nothing: {:?}", h.row());
            h.type_into(typed, "50");
            let got = h.row().state;
            let quarter = |q: Point| state.pivot + (q - state.pivot) * 0.25;
            assert!(got.quad.iter().zip(&state.quad).all(|(g, q)| g.distance(quarter(*q)) < 1e-6), "{typed} linked {linked}: {got:?}");
        }
    }
}

/// About a reference point off the line, a 0 for the side the line lacks changes nothing, in percent and as a length. A
/// linked 0 for its own side takes it to the reference point, as the values next to 0 do, an unlinked one to the point
/// across from it, and the next value brings it back, also after the link was turned off.
#[trial]
fn a_straight_line_typed_to_zero_about_a_point_off_it_comes_back() {
    let level = Rect::new(20.0, 40.0, 220.0, 40.0);
    let px = RulerText::new(RulerUnits::pixels(), UnitKind::Pixels);
    let pivot = Point::new(120.0, 100.0);
    let state = BoxState::new(BoxState::from_rect(level).quad, pivot);
    let near = |got: BoxState, want: &dyn Fn(Point) -> Point| got.quad.iter().zip(&state.quad).all(|(g, q)| g.distance(want(*q)) < 1e-6);
    for (size_unit, whole) in [(SizeUnit::default(), "100"), (SizeUnit::length(px, px), "200")] {
        for (linked, unlink) in [(true, false), (true, true), (false, false)] {
            let case = format!("{size_unit:?}, linked {linked}, unlinked later {unlink}");
            let mut h = harness_of(TransformRow::new(state, 0.0), Config { start: level, linked, size_unit: size_unit.clone(), ..plain() });
            h.type_into("Height", "0");
            assert_eq!(h.row().state, state, "{case}: the line has no H to flatten");
            h.type_into("Width", "0");
            let to = if linked { pivot } else { Point::new(120.0, 40.0) };
            assert!(near(h.row().state, &|_| to), "{case}: {:?}", h.row());
            h.type_into("Height", "50");
            assert!(near(h.row().state, &|_| to), "{case}: H opens nothing: {:?}", h.row());
            if unlink {
                h.host.borrow_mut().linked = false;
                h.fixture.idle(1);
            }
            h.type_into("Width", whole);
            assert!(near(h.row().state, &|q| q), "{case}: {:?}", h.row());
        }
    }
}

/// A box that its skews fold onto one line has one length: W and H both scale the line, take it to 0 and bring it back,
/// with the link on, off or turned off at 0, whichever side is the longer one and whether or not the box's map still has
/// an inverse after rounding.
#[trial]
fn a_box_skewed_onto_a_line_scales_and_comes_back_from_either_field() {
    for (width, height) in [(100.0, 200.0), (200.0, 100.0), (300.0, 300.0)] {
        for (linked, unlink) in [(true, false), (true, true), (false, false)] {
            for (label, back) in [("Width", "Width"), ("Width", "Height"), ("Height", "Width")] {
                let case = format!("{width} x {height}, linked {linked}, unlinked at 0 {unlink}, {label} then {back}");
                let start = Rect::new(0.0, 0.0, width, height);
                let mut h = harness_of(TransformRow::new(BoxState::from_rect(start), 0.0), Config { start, linked, ..plain() });
                h.type_into("Horizontal skew", "45");
                h.type_into("Vertical skew", "45");
                let line = h.row().state;
                let scaled = |h: &Harness, by: f64| {
                    let quad = h.row().state.quad;
                    quad.iter().zip(&line.quad).all(|(got, was)| got.distance(line.pivot + (*was - line.pivot) * by) < 1e-6)
                };
                h.type_into(label, "50");
                assert!(scaled(&h, 0.5) && close(h.number(label), 50.0), "{case}, 50: {:?}", h.row());
                h.type_into(label, "0");
                assert!(scaled(&h, 0.0), "{case}, 0: {:?}", h.row());
                if unlink {
                    h.host.borrow_mut().linked = false;
                    h.fixture.idle(1);
                }
                h.type_into(back, "100");
                assert!(scaled(&h, 1.0) && close(h.number(back), 100.0), "{case}, 100: {:?}", h.row());
            }
        }
    }
}

/// A negative W or H of a box that its skews fold onto one line mirrors the line along itself, whichever side is the
/// longer one, with the link on or off. The line then reads the length typed, turned by a half turn.
#[trial]
fn a_negative_length_mirrors_a_box_skewed_onto_a_line_from_either_field() {
    for (width, height) in [(100.0, 200.0), (200.0, 100.0), (300.0, 300.0)] {
        for (linked, label) in [(true, "Width"), (true, "Height"), (false, "Width"), (false, "Height")] {
            let case = format!("{width} x {height}, linked {linked}, {label}");
            let start = Rect::new(0.0, 0.0, width, height);
            let mut h = harness_of(TransformRow::new(BoxState::from_rect(start), 0.0), Config { start, linked, ..plain() });
            h.type_into("Horizontal skew", "45");
            h.type_into("Vertical skew", "45");
            let line = h.row().state;
            h.type_into(label, "-50");
            let got = h.row().state;
            let mirrored = |q: Point| line.pivot + (q - line.pivot) * -0.5;
            assert!(got.quad.iter().zip(&line.quad).all(|(g, q)| g.distance(mirrored(*q)) < 1e-6), "{case}: {got:?}");
            assert!(close(h.number(label), 50.0) && close(h.number("Angle").abs(), 180.0), "{case}: {} at {}", h.number(label), h.number("Angle"));
        }
    }
}

/// About a reference point off the line, a negative length mirrors the line along itself and does not move it across to
/// the other side of the point, as for a straight line.
#[trial]
fn a_box_folded_onto_a_line_is_mirrored_on_its_own_side_of_the_reference_point() {
    let start = Rect::new(0.0, 0.0, 100.0, 200.0);
    let quad = [Point::new(0.0, 0.0), Point::new(100.0, 100.0), Point::new(300.0, 300.0), Point::new(200.0, 200.0)];
    for (linked, label) in [(true, "Width"), (true, "Height"), (false, "Width"), (false, "Height")] {
        let state = BoxState::new(quad, Point::new(200.0, 0.0));
        let mut h = harness_of(TransformRow::new(state, 45.0), Config { start, linked, ..plain() });
        h.type_into(label, "-50");
        // The point of the line next to the reference point is (100, 100), which comes half as near to it.
        let want = quad.map(|q| Point::new(150.0, 50.0) + (q - Point::new(100.0, 100.0)) * -0.5);
        let got = h.row().state;
        assert!(got.quad.iter().zip(&want).all(|(g, w)| g.distance(*w) < 1e-6), "linked {linked}, {label}: {got:?}");
    }
}

/// The short sides of a long thin box stand across it, upright or leaned, so with the link off H leaves its width alone.
#[trial]
fn a_height_typed_for_a_long_thin_box_leaves_its_width_alone() {
    let start = Rect::new(0.0, 0.0, 100_000.0, 0.000_05);
    for lean in [None, Some("60")] {
        let mut h = harness_of(TransformRow::new(BoxState::from_rect(start), 0.0), Config { start, linked: false, ..plain() });
        if let Some(degrees) = lean {
            h.type_into("Horizontal skew", degrees);
        }
        h.type_into("Height", "50");
        assert!(close(h.number("Height"), 50.0) && close(h.number("Width"), 100.0), "leaned {lean:?}: {:?}", h.row());
        let [left, right, ..] = h.row().state.quad;
        assert!((left.distance(right) - 100_000.0).abs() < 1e-3, "leaned {lean:?}: {:?}", h.row());
    }
}

/// H scales a side that has a length only as the V skew reads it: the two skews lay the box's sides next to each other,
/// a rounding error apart.
#[trial]
fn a_height_read_through_the_vertical_skew_takes_the_length_typed() {
    let start = Rect::new(0.0, 0.0, 100.0, 100.0);
    let quad = [Point::new(0.0, 0.0), Point::new(100.0, 100.0), Point::new(200.0, 200.00000001), Point::new(100.0, 100.00000001)];
    for linked in [false, true] {
        let state = BoxState::new(quad, Point::ORIGIN);
        let mut h = harness_of(TransformRow::new(state, 45.0), Config { start, linked, ..plain() });
        assert!(close(h.number("Height"), 100.0), "linked {linked}: {}", h.number("Height"));
        h.type_into("Height", "50");
        let got = h.row().state.quad;
        // The map of a box this thin moves its corners by up to 0.0002 in rounding.
        assert!(got.iter().zip(&quad).all(|(got, was)| got.distance((was.to_vec2() * 0.5).to_point()) < 1e-3), "linked {linked}: {got:?}");
    }
}

/// A side with no length has nothing for the linked side to follow: a scrub of a level line's H, and a length typed for
/// a side the app gave flat, leave the line as it is.
#[trial]
fn a_side_with_no_length_leaves_the_linked_side_alone() {
    let level = Rect::new(20.0, 40.0, 220.0, 40.0);
    let px = RulerText::new(RulerUnits::pixels(), UnitKind::Pixels);
    let line = BoxState::from_rect(level);
    let mut h = harness_of(TransformRow::new(line, 0.0), Config { start: level, size_unit: SizeUnit::length(px, px), ..plain() });
    h.fixture.record_paint().settle();
    let glyph = h.fixture.texts().iter().find(|painted| painted.text == "H").map(|painted| painted.rect.center()).expect("H's caption shows");
    for by in [40.0, -40.0] {
        h.fixture.drag_at(glyph, egui::vec2(by, 0.0));
        assert_eq!(h.row().state, line, "H scrubbed by {by}");
    }

    let flat = BoxState::from_rect(START).scaled_about_pivot(1.0, 0.0);
    let mut h = harness_of(TransformRow::new(flat, 0.0), plain());
    h.type_into("Height", "50");
    assert_eq!(h.row().state, flat, "a linked H typed for a flat box");
    h.type_into("Width", "0");
    let point = h.row().state;
    assert!(point.quad.iter().all(|q| q.distance(point.pivot) < 1e-6), "a linked W of 0: {point:?}");
    h.type_into("Height", "50");
    assert_eq!(h.row().state, point, "H opens nothing");
    h.type_into("Width", "100");
    assert!(h.row().state.quad.iter().zip(&flat.quad).all(|(got, was)| got.distance(*was) < 1e-6), "W opens the line: {:?}", h.row());
}

/// A typed percentage in X and Y is read against the document's sides, in W against the box's.
#[trial]
fn x_and_y_read_a_typed_percent_against_the_document() {
    let config = Config { document: Some(Size::new(1000.0, 400.0)), ..plain() };
    let mut h = harness_of(TransformRow::new(BoxState::from_rect(START), 0.0), config);
    h.type_into("X position", "50%");
    h.type_into("Y position", "50%");
    h.type_into("Width", "50%");
    let row = h.row();
    assert!((row.state.pivot.x - 500.0).abs() < 1e-6 && (row.state.pivot.y - 200.0).abs() < 1e-6, "{row:?}");
    let width = row.state.quad[0].distance(row.state.quad[1]);
    assert!((width - 100.0).abs() < 1e-6, "{row:?}");
}

/// With the Δ toggle on, X and Y read and move the reference point's offset.
#[trial]
fn relative_x_and_y_read_and_move_by_the_reference_points_offset() {
    let relative = || Config { bar: true, relative: true, ..plain() };
    let start = TransformRow::new(BoxState::from_rect(START), 0.0);
    let mut h = harness_of(start, relative());
    // A fresh box reads 0: typing 0 moves nothing, where an absolute X would move the box to the origin.
    h.type_into("X position", "0");
    assert_eq!(h.row().state, start.state, "a fresh box reads an offset of 0");
    h.type_into("X position", "10");
    let moved = h.row();
    assert!((moved.state.pivot.x - start.state.pivot.x - 10.0).abs() < 1e-9, "{moved:?}");
    assert!(moved.state.quad.iter().zip(&start.state.quad).all(|(p, q)| (p.x - q.x - 10.0).abs() < 1e-9 && (p.y - q.y).abs() < 1e-9), "{moved:?}");
    h.type_into("X position", "10");
    assert_eq!(h.row().state, moved.state, "the offset now reads 10, so typing 10 moves nothing");

    // A fractional Y that the field cannot hold stays exactly where it was when only X is typed.
    let shifted = BoxState::new(start.state.quad.map(|p| Point::new(p.x, p.y + 0.1)), Point::new(start.state.pivot.x, start.state.pivot.y + 0.1));
    let mut h = harness_of(TransformRow::new(shifted, 0.0), relative());
    h.type_into("X position", "20");
    let after = h.row();
    assert!(after.state.quad.iter().zip(&shifted.quad).all(|(p, q)| p.y == q.y), "{after:?}");
    assert_eq!(after.state.pivot.y, shifted.pivot.y);

    // A box flattened to zero height still reads a finite offset.
    let flat =
        BoxState::new([Point::new(0.0, 50.0), Point::new(200.0, 50.0), Point::new(200.0, 50.0), Point::new(0.0, 50.0)], Point::new(100.0, 50.0));
    let mut h = harness_of(TransformRow::new(flat, 0.0), relative());
    h.type_into("X position", "5");
    let row = h.row();
    assert!(row.state.pivot.x.is_finite() && row.state.quad.iter().all(|p| p.x.is_finite() && p.y.is_finite()), "{row:?}");
}

/// An Alt+Enter in W with the link on reports W and Alt, and scales H by W's factor.
#[trial]
fn alt_enter_in_w_with_the_link_on_reports_w_alt_and_scales_h() {
    let mut h = harness();
    let start = h.parts();
    let field = h.target("Width");
    h.fixture.click(&field);
    h.fixture.key(Key::A, Modifiers::COMMAND);
    h.fixture.type_text("50");
    h.fixture.key(Key::Enter, Modifiers::ALT);
    h.fixture.idle(3);
    let host = h.host.borrow();
    assert!(!host.events.is_empty());
    assert_eq!(host.sources.len(), host.events.len(), "one source per event");
    assert!(host.sources.iter().all(|source| *source == TransformSource::Field(TransformField::W)), "{:?}", host.sources);
    assert_eq!(host.submitted.len(), 1, "{:?}", host.submitted);
    assert_eq!(host.submitted[0].0, TransformField::W);
    assert!(host.submitted[0].1.alt, "{:?}", host.submitted);
    drop(host);
    let after = h.parts();
    assert!(after.w != start.w, "W changed");
    assert!((after.h / start.h - after.w / start.w).abs() < 1e-9, "H follows W's factor: {start:?} {after:?}");
}

/// X and Y count from the rulers' zero; a relative offset ignores it.
#[trial]
fn x_and_y_count_from_the_rulers_zero_and_a_relative_offset_ignores_it() {
    let px = RulerText::new(RulerUnits::pixels(), UnitKind::Pixels);
    let rulers = Some(CanvasRulers::new(px, px, Point::new(40.0, 10.0)));
    let start = TransformRow::new(BoxState::from_rect(START), 0.0);
    let mut h = harness_of(start, Config { rulers, ..plain() });
    // X reads the pivot less the zero (60): typing what it reads moves nothing.
    h.type_into("X position", "60");
    h.type_into("Y position", "40");
    assert_eq!(h.row().state, start.state, "typing the value the field reads moves nothing");
    h.type_into("X position", "70");
    h.type_into("Y position", "45");
    let moved = h.row().state;
    assert!((moved.pivot.x - start.state.pivot.x - 10.0).abs() < 1e-9 && (moved.pivot.y - start.state.pivot.y - 5.0).abs() < 1e-9, "{moved:?}");

    let mut h = harness_of(start, Config { bar: true, relative: true, rulers, ..plain() });
    h.type_into("X position", "0");
    assert_eq!(h.row().state, start.state, "a relative offset reads 0 whatever the zero");
    h.type_into("X position", "10");
    assert!((h.row().state.pivot.x - start.state.pivot.x - 10.0).abs() < 1e-9);
}

/// The texts the fields paint for a row binding that reads `read`; `None` is a binding with nothing in it.
fn texts_of(read: Option<Mixed<TransformRow>>) -> Vec<String> {
    let mut linked = true;
    let mut fixture = Fixture::new(move |ui| {
        let row = match read {
            Some(read) => Bind::given(read),
            None => Bind::kept(),
        };
        TransformFields::new("Transform", row, START, Bind::bound(&mut linked)).show(ui);
    });
    fixture.settle();
    fixture.texts().iter().map(|painted| painted.text.clone()).collect()
}

/// A row that reads nothing shows blank fields; a mixed row shows the start box.
#[trial]
fn a_row_that_reads_no_value_shows_blank_fields_and_a_mixed_row_shows_the_start_box() {
    let has_number = |texts: &[String]| texts.iter().any(|text| text.chars().any(|c| c.is_ascii_digit()));
    let start = TransformRow::new(BoxState::from_rect(START), 0.0);
    let blank = texts_of(None);
    let mixed = texts_of(Some(Mixed::Mixed));
    assert!(!has_number(&blank), "{blank:?}");
    assert!(has_number(&mixed), "{mixed:?}");
    assert_eq!(mixed, texts_of(Some(Mixed::Same(start))));
}

/// Typing 50 into W of a distorted box digit by digit gives the box typing it at once gives.
#[trial]
fn typing_50_into_w_of_a_distorted_box_equals_typing_50_once_from_the_start_box() {
    let quad = [Point::new(0.0, 0.0), Point::new(200.0, 0.0), Point::new(220.0, 100.0), Point::new(-20.0, 100.0)];
    let row = TransformRow::new(BoxState::new(quad, Point::new(100.0, 50.0)), 0.0);
    let mut once = harness_of(row, plain());
    once.type_into("Width", "50");
    let mut by_digit = harness_of(row, plain());
    let field = by_digit.target("Width");
    by_digit.fixture.click(&field);
    by_digit.fixture.key(Key::A, Modifiers::COMMAND);
    by_digit.fixture.type_text("5");
    by_digit.fixture.type_text("0");
    by_digit.fixture.key(Key::Enter, Modifiers::NONE);
    by_digit.fixture.idle(3);
    let (a, b) = (once.row(), by_digit.row());
    assert!(a.state.quad.iter().zip(&b.state.quad).all(|(p, q)| p.distance(*q) < 1e-6), "{a:?} {b:?}");
}

/// A host that passes the box as it is now as the start box, so the start box moves with a scrub's own values, keeps
/// the scrub running to its release: the field reads it against the start box it began with. Guards against a field
/// that read the running scrub's value against each pass's start box, so the host's write-back looked like an outside
/// change and cancelled it (`HostChanged`).
#[trial]
fn a_start_box_that_moves_with_a_scrub_keeps_the_scrub_running() {
    let host = Rc::new(RefCell::new((TransformRow::new(BoxState::from_rect(START), 0.0), Vec::new())));
    let shown = Rc::clone(&host);
    let mut linked = true;
    let mut fixture = Fixture::new(move |ui| {
        let (row, events) = &mut *shown.borrow_mut();
        let start = Rect::from_points(row.state.quad[0], row.state.quad[2]);
        events.extend(TransformFields::new("Transform", Bind::bound(row), start, Bind::bound(&mut linked)).show(ui).events);
    });
    fixture.record_paint().settle();
    let glyph = fixture.texts().iter().find(|painted| painted.text == "W").map(|painted| painted.rect.center()).expect("W's caption shows");
    fixture.drag_at(glyph, egui::vec2(40.0, 0.0));
    let (row, events) = &*host.borrow();
    assert!(events.iter().any(|event| matches!(event, EditEvent::Update { .. })), "the scrub ran: {events:?}");
    assert!(!events.iter().any(|event| matches!(event, EditEvent::Cancel { .. })), "the scrub was not cancelled: {events:?}");
    assert!(events.iter().any(|event| matches!(event, EditEvent::Commit { .. })), "the release committed it: {events:?}");
    assert!(row.state.quad[0].distance(row.state.quad[1]) > START.width(), "the scrub widened the box: {row:?}");
}

/// The position-first panel form stands the reference point before the X and W, Y and H rows and the link after them
/// centred across the rows, both clear of every field, in a wide room, a narrow one and a host sized from its content.
#[trial]
fn the_position_first_link_stands_between_the_width_and_height_rows() {
    use craft_ui::contract::ShowContainer as _;
    for (width, content) in [(260.0, false), (400.0, false), (400.0, true)] {
        let mut row = TransformRow::new(BoxState::from_rect(START), 0.0);
        let mut linked = true;
        let mut fixture = Fixture::new(move |ui| {
            let mut show = |ui: &mut egui::Ui| {
                TransformFields::new("Transform", Bind::bound(&mut row), START, Bind::bound(&mut linked))
                    .arrangement(FieldArrangement::PositionFirst)
                    .show(ui)
            };
            if content {
                craft_ui::layout_components::Stack::new().show(ui, |ui, _| show(ui));
            } else {
                show(ui);
            }
        });
        fixture.room(egui::vec2(width, 400.0)).settle();
        let rect = |label: &str| fixture.by_label(label).unwrap_or_else(|| panic!("the fields show {label}")).rect;
        let link = rect("Maintain aspect ratio");
        let reference = rect("Reference point");
        let fields = ["X position", "Width", "Y position", "Height"].map(rect);
        let dump = format!("in {width} (content: {content}): reference {reference:?}, link {link:?}, fields {fields:?}");
        assert!(
            fields.iter().all(|field| !field.intersects(link) && !field.intersects(reference)),
            "no field overlaps the link or the point: {dump}"
        );
        let [x, w, _, h] = fields;
        assert!(
            reference.right() <= x.left() && w.right() <= link.left() && link.right() <= width,
            "point, fields, link in order, inside the room: {dump}"
        );
        assert!(h.top() >= w.bottom(), "H is under W: {dump}");
        let middle = (w.top() + h.bottom()) / 2.0;
        assert!((link.center().y - middle).abs() <= 1.0, "the link is centred across the two rows: {dump}");
    }
}

#[trial]
fn column_order_tabs_through_position_then_size_without_moving_rows() {
    use craft_ui::testing::{access::focused_key, focus::AccessActionKind};
    let labels = ["X position", "Y position", "Width", "Height", "Maintain aspect ratio", "Reference point"];
    let mut baseline_row = TransformRow::new(BoxState::from_rect(START), 0.0);
    let mut baseline_linked = true;
    let mut baseline = Fixture::new(move |ui| {
        TransformFields::new("Transform", Bind::bound(&mut baseline_row), START, Bind::bound(&mut baseline_linked))
            .arrangement(FieldArrangement::PositionFirst)
            .show(ui);
    });
    baseline.room(egui::vec2(400.0, 400.0)).settle();
    let baseline_rects = labels.map(|name| baseline.by_label(name).unwrap_or_else(|| panic!("missing baseline {name}")).rect);
    let mut row = TransformRow::new(BoxState::from_rect(START), 0.0);
    let mut linked = true;
    let mut fixture = Fixture::new(move |ui| {
        TransformFields::new("Transform", Bind::bound(&mut row), START, Bind::bound(&mut linked))
            .arrangement(FieldArrangement::PositionFirstColumnOrder)
            .show(ui);
    });
    fixture.room(egui::vec2(400.0, 400.0)).settle();
    let fields = ["X position", "Y position", "Width", "Height"].map(|name| fixture.by_label(name).unwrap_or_else(|| panic!("missing {name}")));
    let [x, y, w, h] = fields;
    for (name, expected) in labels.into_iter().zip(baseline_rects) {
        let actual = fixture.by_label(name).unwrap_or_else(|| panic!("missing {name}")).rect;
        assert!(
            (actual.min - expected.min).length() <= 0.5 && (actual.max - expected.max).length() <= 0.5,
            "{name} moved: baseline {expected:?}, column order {actual:?}"
        );
    }
    fixture.access(AccessActionKind::Focus, &x).settle();
    assert_eq!(focused_key(fixture.tree()), x.node);
    for field in [y, w, h] {
        fixture.key(Key::Tab, Modifiers::NONE).settle();
        assert_eq!(focused_key(fixture.tree()), field.node);
    }
    for field in [w, y, x] {
        fixture.key(Key::Tab, Modifiers::SHIFT).settle();
        assert_eq!(focused_key(fixture.tree()), field.node);
    }
}

#[trial]
fn column_order_reference_only_keeps_the_existing_layout() {
    let bounds = |arrangement| {
        let mut row = TransformRow::new(BoxState::from_rect(START), 0.0);
        let mut linked = true;
        let mut groups = TransformGroups::NONE;
        groups.reference = true;
        let mut fixture = Fixture::new(move |ui| {
            TransformFields::new("Transform", Bind::bound(&mut row), START, Bind::bound(&mut linked))
                .arrangement(arrangement)
                .groups(groups)
                .show(ui);
        });
        fixture.room(egui::vec2(400.0, 400.0)).settle();
        fixture.by_label("Reference point").expect("reference shows").rect
    };
    assert_eq!(bounds(FieldArrangement::PositionFirstColumnOrder), bounds(FieldArrangement::PositionFirst));
}

#[trial]
fn column_order_skips_hidden_groups() {
    use craft_ui::testing::{access::focused_key, focus::AccessActionKind};
    for (position, first, second) in [(true, "X position", "Y position"), (false, "Width", "Height")] {
        let mut row = TransformRow::new(BoxState::from_rect(START), 0.0);
        let mut linked = true;
        let mut groups = TransformGroups::NONE;
        groups.position = position;
        groups.size = !position;
        let mut fixture = Fixture::new(move |ui| {
            TransformFields::new("Transform", Bind::bound(&mut row), START, Bind::bound(&mut linked))
                .arrangement(FieldArrangement::PositionFirstColumnOrder)
                .groups(groups)
                .show(ui);
        });
        fixture.settle();
        let first = fixture.by_label(first).expect("first field shows");
        let second = fixture.by_label(second).expect("second field shows");
        fixture.access(AccessActionKind::Focus, &first).settle();
        fixture.key(Key::Tab, Modifiers::NONE).settle();
        assert_eq!(focused_key(fixture.tree()), second.node);
    }
}

/// Fields whose edit target changes drop the value typed into one of them, even when the new target's box is the
/// same, and keep the focus: a later Enter commits nothing, and the next value typed goes to the new target.
#[trial]
fn changing_the_edit_target_drops_a_typed_value_with_equal_boxes() {
    use std::cell::Cell;
    let start = TransformRow::new(BoxState::from_rect(START), 0.0);
    for label in ["X position", "Width", "Angle"] {
        let target = Rc::new(Cell::new(0_usize));
        let rows = Rc::new([RefCell::new(start), RefCell::new(start)]);
        let events = Rc::new(RefCell::new(Vec::new()));
        let (shown_target, shown_rows, shown_events) = (Rc::clone(&target), Rc::clone(&rows), Rc::clone(&events));
        let mut linked = true;
        let mut fixture = Fixture::new(move |ui| {
            let current = shown_target.get();
            let row = &mut *shown_rows[current].borrow_mut();
            let out = TransformFields::new("Transform", Bind::bound(row), START, Bind::bound(&mut linked)).edit_target(current).show(ui);
            shown_events.borrow_mut().extend(out.events);
        });
        fixture.record_paint().settle();
        let field = fixture.by_label(label).unwrap_or_else(|| panic!("the fields show {label}"));
        fixture.click(&field).settle();
        fixture.key(Key::A, Modifiers::COMMAND).type_text("10+").settle();
        assert!(fixture.texts().iter().any(|painted| painted.text == "10+"), "{label} shows the typed value");

        target.set(1);
        fixture.settle();
        assert!(!fixture.texts().iter().any(|painted| painted.text == "10+"), "{label} drops the typed value");
        events.borrow_mut().clear();
        fixture.key(Key::Enter, Modifiers::NONE).settle();
        assert_eq!((*rows[0].borrow(), *rows[1].borrow()), (start, start), "Enter after the change commits nothing ({label})");
        assert!(
            !events.borrow().iter().any(|event| matches!(event, EditEvent::Commit { .. })),
            "Enter after the change emits no commit ({label}): {:?}",
            events.borrow()
        );

        fixture.key(Key::A, Modifiers::COMMAND).type_text("5+8").key(Key::Enter, Modifiers::NONE).settle();
        assert_eq!(*rows[0].borrow(), start, "the first box keeps its value ({label})");
        assert_ne!(*rows[1].borrow(), start, "the next value goes to the new target ({label})");
    }
}

/// A typed value that previews on one box, ended by the edit target's change, and a caption scrub ended the same way put
/// nothing into the new target's box: the old box they began from is not written over the new one.
#[trial]
fn an_edit_ended_by_a_new_edit_target_leaves_the_new_box_alone() {
    use std::cell::Cell;
    let first = TransformRow::new(BoxState::from_rect(START), 0.0);
    let second = TransformRow::new(BoxState::from_rect(Rect::new(300.0, 50.0, 420.0, 130.0)), 0.0);
    let target = Rc::new(Cell::new(0_usize));
    let rows = Rc::new([RefCell::new(first), RefCell::new(second)]);
    let (shown_target, shown_rows) = (Rc::clone(&target), Rc::clone(&rows));
    let mut linked = true;
    let mut fixture = Fixture::new(move |ui| {
        let current = shown_target.get();
        let row = &mut *shown_rows[current].borrow_mut();
        let start = Rect::from_points(row.state.quad[0], row.state.quad[2]);
        TransformFields::new("Transform", Bind::bound(row), start, Bind::bound(&mut linked)).edit_target(current).show(ui);
    });
    fixture.record_paint().settle();
    let field = fixture.by_label("X position").expect("the fields show X position");
    fixture.click(&field).settle();
    fixture.key(Key::A, Modifiers::COMMAND).type_text("150").settle();
    assert_ne!(*rows[0].borrow(), first, "the typed value previews on the first box");
    target.set(1);
    fixture.settle();
    assert_eq!(*rows[1].borrow(), second, "the typed value's end leaves the new target's box alone");
    fixture.key(Key::Enter, Modifiers::NONE).settle();
    assert_eq!(*rows[1].borrow(), second, "Enter after the change commits nothing to the new box");

    target.set(0);
    fixture.settle();
    let glyph = fixture.texts().iter().find(|painted| painted.text == "X").map(|painted| painted.rect.center()).expect("X's caption shows");
    let before_scrub = *rows[0].borrow();
    fixture.drag_hold_at(glyph, egui::vec2(40.0, 0.0));
    assert_ne!(*rows[0].borrow(), before_scrub, "the held caption drag scrubs the first box before the switch");
    target.set(1);
    fixture.frame(Vec::new());
    let shown: Vec<String> = fixture.texts().iter().map(|painted| painted.text.clone()).collect();
    assert!(shown.iter().any(|text| text.starts_with("360")), "the first pass after the change shows the new box's X: {shown:?}");
    fixture.settle();
    assert_eq!(*rows[1].borrow(), second, "the scrub's end leaves the new target's box alone");
    fixture.release_at(glyph + egui::vec2(40.0, 0.0)).settle();
    assert_eq!(*rows[1].borrow(), second, "the release after the change commits nothing to the new box");
}

/// Escape in the target-switch pass leaves a mixed selection mixed; on the same target it restores the scrub's box.
#[trial]
fn an_escape_during_an_edit_target_switch_leaves_the_new_binding_mixed() {
    use std::cell::Cell;
    let first = TransformRow::new(BoxState::from_rect(START), 0.0);
    for switch_target in [false, true] {
        let target = Rc::new(Cell::new(0_usize));
        let rows = Rc::new([RefCell::new(Mixed::Same(first)), RefCell::new(Mixed::Mixed)]);
        let events = Rc::new(RefCell::new(Vec::new()));
        let (shown_target, shown_rows, shown_events) = (Rc::clone(&target), Rc::clone(&rows), Rc::clone(&events));
        let mut linked = true;
        let mut fixture = Fixture::new(move |ui| {
            let current = shown_target.get();
            let row = &mut *shown_rows[current].borrow_mut();
            let out = TransformFields::new("Transform", Bind::bound_mixed(row), START, Bind::bound(&mut linked)).edit_target(current).show(ui);
            shown_events.borrow_mut().extend(out.events);
        });
        fixture.record_paint().settle();
        let glyph = fixture.texts().iter().find(|painted| painted.text == "X").map(|painted| painted.rect.center()).expect("X's caption shows");
        fixture.drag_hold_at(glyph, egui::vec2(40.0, 0.0)).settle();
        assert_ne!(*rows[0].borrow(), Mixed::Same(first), "the scrub previews on the first box");
        events.borrow_mut().clear();

        craft_ui::runtime::edit::cancel_all(fixture.ctx(), CancelReason::Escape);
        if switch_target {
            target.set(1);
        }
        fixture.frame(Vec::new());
        if switch_target {
            assert_eq!(*rows[1].borrow(), Mixed::Mixed, "Escape during a target switch leaves the new binding mixed");
            assert!(events.borrow().iter().all(|event| event.landed().is_none()), "the old target's cancellation writes no box");
            assert!(
                matches!(events.borrow().last(), Some(EditEvent::Cancel { reason: CancelReason::Escape, before: None, .. })),
                "the old target's Escape cancellation restores nothing"
            );
        } else {
            assert_eq!(*rows[0].borrow(), Mixed::Same(first), "Escape on the same target restores the scrub's starting box");
            assert!(
                matches!(events.borrow().last(), Some(EditEvent::Cancel { reason: CancelReason::Escape, before: Some(Mixed::Same(row)), .. }) if *row == first),
                "the same target's Escape cancellation carries the starting box"
            );
        }
        events.borrow_mut().clear();
        fixture.release_at(glyph + egui::vec2(40.0, 0.0)).settle();
        let current = target.get();
        let expected = if switch_target { Mixed::Mixed } else { Mixed::Same(first) };
        assert_eq!(*rows[current].borrow(), expected, "release after Escape leaves the binding alone");
        assert!(events.borrow().iter().all(|event| event.landed().is_none()), "release after Escape writes no box");
    }
}

/// A scrub hidden during a target switch cannot restore a box into the mixed binding when its field returns.
#[trial]
fn a_hidden_scrubs_delayed_cancellation_leaves_the_new_binding_mixed() {
    use std::cell::Cell;
    let first = TransformRow::new(BoxState::from_rect(START), 0.0);
    let target = Rc::new(Cell::new(0_usize));
    let hidden = Rc::new(Cell::new(false));
    let rows = Rc::new([RefCell::new(Mixed::Same(first)), RefCell::new(Mixed::Mixed)]);
    let events = Rc::new(RefCell::new(Vec::new()));
    let (shown_target, shown_hidden) = (Rc::clone(&target), Rc::clone(&hidden));
    let (shown_rows, shown_events) = (Rc::clone(&rows), Rc::clone(&events));
    let mut linked = true;
    let mut fixture = Fixture::new(move |ui| {
        let current = shown_target.get();
        let row = &mut *shown_rows[current].borrow_mut();
        let groups = TransformGroups { position: !shown_hidden.get(), ..TransformGroups::ALL };
        let out =
            TransformFields::new("Transform", Bind::bound_mixed(row), START, Bind::bound(&mut linked)).edit_target(current).groups(groups).show(ui);
        shown_events.borrow_mut().extend(out.events);
    });
    fixture.record_paint().settle();
    let glyph = fixture.texts().iter().find(|painted| painted.text == "X").map(|painted| painted.rect.center()).expect("X's caption shows");
    fixture.drag_hold_at(glyph, egui::vec2(40.0, 0.0)).settle();
    assert_ne!(*rows[0].borrow(), Mixed::Same(first), "the scrub previews on the first box");
    events.borrow_mut().clear();

    target.set(1);
    hidden.set(true);
    fixture.frame(Vec::new());
    assert!(fixture.by_label("X position").is_none(), "the scrubbed field is hidden during the target switch");
    assert!(events.borrow().is_empty(), "the hidden field has not yet reported its cancellation");
    hidden.set(false);
    fixture.frame(Vec::new());
    assert_eq!(*rows[1].borrow(), Mixed::Mixed, "the returning field's delayed cancellation leaves the new binding mixed");
    assert!(
        matches!(events.borrow().last(), Some(EditEvent::Cancel { reason: CancelReason::Removed, before: None, .. })),
        "the returning field reports Removed without a restoration"
    );
    events.borrow_mut().clear();
    fixture.release_at(glyph + egui::vec2(40.0, 0.0)).settle();
    assert_eq!(*rows[1].borrow(), Mixed::Mixed, "release after the delayed cancellation leaves the new binding mixed");
    assert!(events.borrow().iter().all(|event| event.landed().is_none()), "release after the delayed cancellation writes no box");
}

/// A scrub hidden across switches away and back cannot restore into the original target's now-mixed binding.
#[trial]
fn a_hidden_scrubs_delayed_cancellation_leaves_the_returned_binding_mixed() {
    use std::cell::Cell;
    let first = TransformRow::new(BoxState::from_rect(START), 0.0);
    let target = Rc::new(Cell::new(0_usize));
    let hidden = Rc::new(Cell::new(false));
    let rows = Rc::new([RefCell::new(Mixed::Same(first)), RefCell::new(Mixed::Mixed)]);
    let events = Rc::new(RefCell::new(Vec::new()));
    let (shown_target, shown_hidden) = (Rc::clone(&target), Rc::clone(&hidden));
    let (shown_rows, shown_events) = (Rc::clone(&rows), Rc::clone(&events));
    let mut linked = true;
    let mut fixture = Fixture::new(move |ui| {
        let current = shown_target.get();
        let row = &mut *shown_rows[current].borrow_mut();
        let groups = TransformGroups { position: !shown_hidden.get(), ..TransformGroups::ALL };
        let out =
            TransformFields::new("Transform", Bind::bound_mixed(row), START, Bind::bound(&mut linked)).edit_target(current).groups(groups).show(ui);
        shown_events.borrow_mut().extend(out.events);
    });
    fixture.record_paint().settle();
    let glyph = fixture.texts().iter().find(|painted| painted.text == "X").map(|painted| painted.rect.center()).expect("X's caption shows");
    fixture.drag_hold_at(glyph, egui::vec2(40.0, 0.0)).settle();
    assert_ne!(*rows[0].borrow(), Mixed::Same(first), "the scrub previews on the first box");
    events.borrow_mut().clear();

    hidden.set(true);
    target.set(1);
    fixture.frame(Vec::new());
    assert!(fixture.by_label("X position").is_none(), "the scrubbed field is hidden while switching away");
    *rows[0].borrow_mut() = Mixed::Mixed;
    target.set(0);
    fixture.frame(Vec::new());
    assert!(fixture.by_label("X position").is_none(), "the scrubbed field stays hidden while switching back");
    assert!(events.borrow().is_empty(), "the hidden field has not yet reported its cancellation");

    hidden.set(false);
    fixture.frame(Vec::new());
    assert_eq!(*rows[0].borrow(), Mixed::Mixed, "the delayed cancellation after switching away and back leaves A's binding mixed");
    assert!(
        matches!(events.borrow().last(), Some(EditEvent::Cancel { reason: CancelReason::Removed, before: None, .. })),
        "the returning field reports Removed without a restoration after switching away and back"
    );
    events.borrow_mut().clear();
    fixture.release_at(glyph + egui::vec2(40.0, 0.0)).settle();
    assert_eq!(*rows[0].borrow(), Mixed::Mixed, "release after the delayed cancellation leaves A's binding mixed");
    assert!(events.borrow().iter().all(|event| event.landed().is_none()), "release after the delayed cancellation writes no box");
}

/// A caption scrub stays canceled until release when the new target has the same starting X and a different Y.
#[trial]
fn a_caption_scrub_stays_canceled_for_a_new_edit_target_with_equal_x() {
    use std::cell::Cell;
    let first = TransformRow::new(BoxState::from_rect(START), 0.0);
    let second = TransformRow::new(BoxState::from_rect(Rect::new(0.0, 50.0, 200.0, 150.0)), 0.0);
    let target = Rc::new(Cell::new(0_usize));
    let rows = Rc::new([RefCell::new(first), RefCell::new(second)]);
    let (shown_target, shown_rows) = (Rc::clone(&target), Rc::clone(&rows));
    let mut linked = true;
    let mut fixture = Fixture::new(move |ui| {
        let current = shown_target.get();
        let row = &mut *shown_rows[current].borrow_mut();
        let start = Rect::from_points(row.state.quad[0], row.state.quad[2]);
        TransformFields::new("Transform", Bind::bound(row), start, Bind::bound(&mut linked)).edit_target(current).show(ui);
    });
    fixture.record_paint().settle();
    let glyph = fixture.texts().iter().find(|painted| painted.text == "X").map(|painted| painted.rect.center()).expect("X's caption shows");
    fixture.drag_hold_at(glyph, egui::vec2(40.0, 0.0));
    assert_ne!(*rows[0].borrow(), first, "the scrub previews on the first box");

    target.set(1);
    fixture.settle();
    assert_eq!(*rows[1].borrow(), second, "the target change leaves the new box alone");
    let end = glyph + egui::vec2(80.0, 0.0);
    fixture.frame(vec![egui::Event::PointerMoved(end)]).settle();
    assert_eq!(*rows[1].borrow(), second, "further movement leaves the new box alone");
    fixture.release_at(end).settle();
    assert_eq!(*rows[1].borrow(), second, "the release commits nothing to the new box");
}

/// A caption press on the old box cannot scrub a new box with the same X; a fresh press can.
#[trial]
fn a_pending_caption_scrub_leaves_a_new_edit_target_with_equal_x_alone() {
    use std::cell::Cell;
    let first = TransformRow::new(BoxState::from_rect(START), 0.0);
    let second = TransformRow::new(BoxState::from_rect(Rect::new(0.0, 50.0, 200.0, 150.0)), 0.0);
    let target = Rc::new(Cell::new(0_usize));
    let rows = Rc::new([RefCell::new(first), RefCell::new(second)]);
    let events = Rc::new(RefCell::new(Vec::new()));
    let (shown_target, shown_rows, shown_events) = (Rc::clone(&target), Rc::clone(&rows), Rc::clone(&events));
    let mut linked = true;
    let mut fixture = Fixture::new(move |ui| {
        let current = shown_target.get();
        let row = &mut *shown_rows[current].borrow_mut();
        let start = Rect::from_points(row.state.quad[0], row.state.quad[2]);
        let out = TransformFields::new("Transform", Bind::bound(row), start, Bind::bound(&mut linked)).edit_target(current).show(ui);
        shown_events.borrow_mut().extend(out.events);
    });
    fixture.record_paint().settle();
    let glyph = fixture.texts().iter().find(|painted| painted.text == "X").map(|painted| painted.rect.center()).expect("X's caption shows");
    fixture.frame(vec![egui::Event::PointerMoved(glyph)]);
    fixture.frame(vec![egui::Event::PointerButton { pos: glyph, button: egui::PointerButton::Primary, pressed: true, modifiers: Modifiers::NONE }]);
    assert!(events.borrow().is_empty(), "the pending press starts no edit");

    target.set(1);
    fixture.frame(Vec::new());
    let end = glyph + egui::vec2(80.0, 0.0);
    for step in 1..=4 {
        fixture.frame(vec![egui::Event::PointerMoved(glyph + egui::vec2(20.0 * step as f32, 0.0))]).settle();
        assert_eq!(*rows[1].borrow(), second, "the old press leaves the new box alone");
        assert!(events.borrow().is_empty(), "the old press emits no edit for the new box");
    }
    fixture.release_at(end).settle();
    assert_eq!(*rows[1].borrow(), second, "the old press's release leaves the new box alone");
    assert!(events.borrow().is_empty(), "the old press's release emits nothing");

    fixture.drag_at(glyph, egui::vec2(40.0, 0.0));
    assert_ne!(*rows[1].borrow(), second, "a fresh press scrubs the new box");
    assert!(events.borrow().iter().any(|event| matches!(event, EditEvent::Commit { .. })), "a fresh press commits the transform");
}

/// A caption scrub that previews on the box, ended by the app's Undo, leaves the box the Undo restored: the box the
/// scrub began from is not written over it, and the release commits nothing.
#[trial]
fn a_scrub_ended_by_an_undo_keeps_the_undone_box() {
    let first = TransformRow::new(BoxState::from_rect(START), 0.0);
    let undone = TransformRow::new(BoxState::from_rect(Rect::new(300.0, 50.0, 420.0, 130.0)), 0.0);
    let row = Rc::new(RefCell::new(first));
    let shown_row = Rc::clone(&row);
    let events = Rc::new(RefCell::new(Vec::new()));
    let shown_events = Rc::clone(&events);
    let mut linked = true;
    let mut fixture = Fixture::new(move |ui| {
        let row = &mut *shown_row.borrow_mut();
        shown_events.borrow_mut().extend(TransformFields::new("Transform", Bind::bound(row), START, Bind::bound(&mut linked)).show(ui).events);
    });
    fixture.record_paint().settle();
    let glyph = fixture.texts().iter().find(|painted| painted.text == "X").map(|painted| painted.rect.center()).expect("X's caption shows");
    fixture.drag_hold_at(glyph, egui::vec2(40.0, 0.0));
    fixture.settle();
    assert_ne!(*row.borrow(), first, "the scrub previews on the box");
    // The app's Undo cancels every running gesture before it changes the document.
    craft_ui::runtime::edit::cancel_all(fixture.ctx(), CancelReason::UndoDuringGesture);
    *row.borrow_mut() = undone;
    fixture.settle();
    assert_eq!(*row.borrow(), undone, "the scrub's end leaves the box the Undo restored");
    assert!(
        matches!(events.borrow().last(), Some(EditEvent::Cancel { reason: CancelReason::UndoDuringGesture, before: None, .. })),
        "the scrub ends with an Undo cancellation without a prior value: {:?}",
        events.borrow()
    );
    events.borrow_mut().clear();
    fixture.release_at(glyph + egui::vec2(40.0, 0.0)).settle();
    assert_eq!(*row.borrow(), undone, "the release after the Undo commits nothing");
    assert!(!events.borrow().iter().any(|event| matches!(event, EditEvent::Commit { .. })), "the release emits no commit: {:?}", events.borrow());
}

/// Escape in a field, and Enter in an emptied one, take back what the field changed. What the app changed in the row after the
/// last typed number, before or after the text is deleted, stays: a turn, a move, the side that follows through the link
/// and the reference point.
#[trial]
fn a_value_that_the_app_changes_during_a_field_edit_stays() {
    type Change = fn(&BoxState) -> BoxState;
    let turned: Change = |state| state.turned_about_pivot(0.5);
    let moved: Change = |state| state.moved(Vec2::new(10.0, 5.0));
    let higher: Change = |state| state.scaled_about_pivot(1.0, 3.0);
    let corner: Change = |state| BoxState::new(state.quad, state.quad[0]);
    let delete = |h: &mut Harness| {
        h.fixture.key(Key::A, Modifiers::COMMAND).key(Key::Backspace, Modifiers::NONE).settle();
    };
    // The last column is the box after the edit when the app changed it beside the typed number, made from the one before.
    let cases: [(&str, &str, Change, Change); 6] = [
        ("X position", "50", turned, turned),
        ("X position", "50", corner, corner),
        ("Width", "50", corner, corner),
        ("Width", "50", turned, turned),
        // The linked height was at a half when the app made it three times as high.
        ("Width", "50", higher, |state| state.scaled_about_pivot(1.0, 1.5)),
        ("Angle", "30", moved, moved),
    ];
    for (row, (label, text, app, beside)) in cases.into_iter().enumerate() {
        for (end, deleted_first) in [(Key::Escape, false), (Key::Enter, false), (Key::Enter, true)] {
            let case = format!("row {row}, {text} in {label}, {end:?}, deleted first: {deleted_first}");
            let mut h = harness();
            let start = h.row();
            let field = h.target(label);
            h.fixture.click(&field);
            h.fixture.key(Key::A, Modifiers::COMMAND).type_text(text).settle();
            assert_ne!(h.row().state, start.state, "{case}: the typed number applies");
            if deleted_first {
                delete(&mut h);
                assert_eq!(h.row().state, start.state, "{case}: the emptied field gives the box back");
            }
            let changed = app(&h.row().state);
            h.host.borrow_mut().row.state = changed;
            h.fixture.settle();
            if end == Key::Enter && !deleted_first {
                delete(&mut h);
            }
            h.fixture.key(end, Modifiers::NONE).settle();
            let (left, wanted) = (h.row().state, if deleted_first { app(&start.state) } else { beside(&start.state) });
            let off = left.quad.iter().zip(&wanted.quad).map(|(a, b)| a.distance(*b)).fold(left.pivot.distance(wanted.pivot), f64::max);
            assert!(off < 1e-6, "{case}: {left:?} against {wanted:?}");
            assert!(matches!(h.host.borrow().events.last(), Some(EditEvent::Cancel { .. })), "{case}: the edit ends as a cancel");
        }
    }
}

/// A turn that the app makes in the pass in which it takes a typed number stays after Escape.
#[trial]
fn a_turn_in_the_pass_of_a_typed_number_stays_after_escape() {
    let first = TransformRow::new(BoxState::from_rect(START), 0.0);
    let row = Rc::new(RefCell::new(first));
    let shown = Rc::clone(&row);
    let mut linked = true;
    let turned = Rc::new(RefCell::new(false));
    let done = Rc::clone(&turned);
    let mut fixture = Fixture::new(move |ui| {
        let row = &mut *shown.borrow_mut();
        let out = TransformFields::new("Transform", Bind::bound(&mut *row), START, Bind::bound(&mut linked)).show(ui);
        let typed = out.events.iter().any(|event| matches!(event, EditEvent::Update { .. }));
        if typed && !done.replace(true) {
            row.state = row.state.turned_about_pivot(0.5);
        }
    });
    fixture.settle();
    let field = fixture.by_label("X position").expect("the fields show X");
    fixture.click(&field);
    fixture.key(Key::A, Modifiers::COMMAND).type_text("5").settle();
    assert!(*turned.borrow(), "the app turns the box");
    fixture.key(Key::Escape, Modifiers::NONE).settle();
    let (left, wanted) = (row.borrow().state, first.state.turned_about_pivot(0.5));
    let off = left.quad.iter().zip(&wanted.quad).map(|(a, b)| a.distance(*b)).fold(left.pivot.distance(wanted.pivot), f64::max);
    assert!(off < 1e-6, "{left:?} against {wanted:?}");
}

/// An app that stores whole units changes each value it is given. Escape still gives the box from before the edit back, with
/// the side that followed through the link.
#[trial]
fn escape_gives_the_box_back_to_an_app_that_rounds_it() {
    let first = TransformRow::new(BoxState::from_rect(START), 0.0);
    let row = Rc::new(RefCell::new(first));
    let shown = Rc::clone(&row);
    let mut linked = true;
    let mut fixture = Fixture::new(move |ui| {
        let row = &mut *shown.borrow_mut();
        let _ = TransformFields::new("Transform", Bind::bound(row), START, Bind::bound(&mut linked)).show(ui);
        *row = TransformRow::new(BoxState::new(row.state.quad.map(Point::round), row.state.pivot), row.skew_v);
    });
    fixture.settle();
    let field = fixture.by_label("Width").expect("the fields show Width");
    fixture.click(&field);
    fixture.key(Key::A, Modifiers::COMMAND).type_text("33.3").settle();
    assert_ne!(row.borrow().state, first.state, "the typed number applies");
    fixture.key(Key::Escape, Modifiers::NONE).settle();
    assert_eq!(row.borrow().state, first.state);
}

/// Four decimals for millimetres and one for everything else, as a host might ask.
fn four_for_millimetres(kind: UnitKind) -> usize {
    if kind == UnitKind::Millimetres { 4 } else { 1 }
}

/// The fields of the start box measured in millimetres (a document unit is a point), with `length_decimals`.
fn millimetres(length_decimals: Option<fn(UnitKind) -> usize>) -> Harness {
    let mm = RulerText::new(RulerUnits::new(25.4 / 72.0, Ticks::decimal(false)), UnitKind::Millimetres);
    let config = Config { rulers: Some(CanvasRulers::new(mm, mm, Point::ZERO)), size_unit: SizeUnit::length(mm, mm), length_decimals, ..plain() };
    harness_of(TransformRow::new(BoxState::from_rect(START), 0.0), config)
}

/// A host's length decimals set what X, Y, W and H show: with four for millimetres the 100 pt side reads 35.2778 and a
/// typed change of 0.001 mm sets that height; without the rule the unit's own two decimals show 35.28.
#[trial]
fn a_hosts_length_decimals_show_finer_millimetres() {
    let texts = |h: &Harness| h.fixture.texts().iter().map(|painted| painted.text.clone()).collect::<Vec<_>>();
    let start = BoxState::from_rect(START);

    let mut h = millimetres(Some(four_for_millimetres));
    let shown = texts(&h);
    assert!(shown.iter().any(|text| text.contains("35.2778")), "H shows four decimals: {shown:?}");
    assert!(shown.iter().any(|text| text.contains("70.5556")), "W shows four decimals: {shown:?}");
    h.type_into("Height", "35.2788");
    let height = h.row().state.quad[0].distance(h.row().state.quad[3]);
    assert!(h.row().state != start && (height * 25.4 / 72.0 - 35.2788).abs() < 1e-9, "a 0.001 mm change applies: {:?}", h.row());

    let shown = texts(&millimetres(None));
    assert!(shown.iter().any(|text| text.contains("35.28")) && !shown.iter().any(|text| text.contains("35.2778")), "{shown:?}");
}

/// Centimeters across and millimeters down in a document of points, for the rulers and for W and H, with
/// `length_steps`; `bar` shows the bar form.
fn centimeters_by_millimeters(bar: bool, length_steps: Option<fn(UnitKind) -> f64>) -> Config {
    let ruler = |per_inch: f64, kind| RulerText::new(RulerUnits::new(per_inch / 72.0, Ticks::decimal(false)), kind);
    let (cm, mm) = (ruler(2.54, UnitKind::Centimetres), ruler(25.4, UnitKind::Millimetres));
    Config { bar, rulers: Some(CanvasRulers::new(cm, mm, Point::ZERO)), size_unit: SizeUnit::length(cm, mm), length_steps, ..plain() }
}

impl Harness {
    /// The number the field named `label` holds, in its unit.
    fn number(&self, label: &str) -> f64 {
        let node = self.target(label).node;
        self.fixture.tree().numeric_of(node).and_then(|numeric| numeric.value).unwrap_or_else(|| panic!("{label} reads a number"))
    }

    /// How far `key` with `mods` moves the field named `label` from `from`, in its unit.
    fn stepped(&mut self, label: &str, from: &str, key: Key, mods: Modifiers) -> f64 {
        self.type_into(label, from);
        let before = self.number(label);
        let field = self.target(label);
        self.fixture.click(&field);
        self.fixture.key(key, mods);
        self.fixture.key(Key::Enter, Modifiers::NONE);
        self.fixture.idle(3);
        self.number(label) - before
    }
}

fn close(a: f64, b: f64) -> bool {
    (a - b).abs() < 1e-6
}

/// With a step rule every length field steps by its own axis's unit, in the panel and the bar form, and Shift and Alt
/// scale that step; the angle keeps whole degrees. Without the rule a field steps by a whole unit.
#[trial]
fn a_hosts_length_steps_move_each_length_field_by_its_own_units_step() {
    for bar in [false, true] {
        let start = || TransformRow::new(BoxState::from_rect(START), 0.0);
        let mut h = harness_of(start(), centimeters_by_millimeters(bar, Some(UnitKind::step)));
        // Wide enough that the whole bar is in view.
        h.fixture.room(egui::vec2(1600.0, 400.0)).settle();
        for (label, kind) in [
            ("X position", UnitKind::Centimetres),
            ("Y position", UnitKind::Millimetres),
            ("Width", UnitKind::Centimetres),
            ("Height", UnitKind::Millimetres),
        ] {
            let step = kind.step();
            let up = h.stepped(label, "20", Key::ArrowUp, Modifiers::NONE);
            assert!(close(up, step), "{label} (bar: {bar}) moves by its unit's step: {up}");
            let down = h.stepped(label, "20", Key::ArrowDown, Modifiers::SHIFT);
            assert!(close(down, -10.0 * step), "{label} (bar: {bar}) moves by ten steps with Shift: {down}");
            let fine = h.stepped(label, "20", Key::ArrowUp, Modifiers::ALT);
            assert!(close(fine, step / 10.0), "{label} (bar: {bar}) moves by a tenth with Alt: {fine}");
        }
        let angle = h.stepped("Angle", "20", Key::ArrowUp, Modifiers::NONE);
        assert!(close(angle, 1.0), "the angle keeps whole degrees: {angle}");

        let mut h = harness_of(start(), centimeters_by_millimeters(bar, None));
        h.fixture.room(egui::vec2(1600.0, 400.0)).settle();
        let whole = h.stepped("X position", "20", Key::ArrowUp, Modifiers::NONE);
        assert!(close(whole, 1.0), "without the rule X moves by a whole unit: {whole}");
    }
}

/// A percentage W keeps its whole percent under a step rule: the rule is asked for lengths only.
#[trial]
fn a_length_step_leaves_a_percentage_alone() {
    let config = Config { size_unit: SizeUnit::default(), ..centimeters_by_millimeters(false, Some(|_| 0.1)) };
    let mut h = harness_of(TransformRow::new(BoxState::from_rect(START), 0.0), config);
    let percent = h.stepped("Width", "50", Key::ArrowUp, Modifiers::NONE);
    assert!(close(percent, 1.0), "{percent}");
}

/// Picas across and millimeters down in a document of points, for the rulers and for W and H, with `bare_lengths`; `bar`
/// shows the bar form.
fn picas_by_millimeters(bar: bool, bare_lengths: Option<fn(UnitKind) -> Option<UnitKind>>) -> Harness {
    let ruler = |per_doc: f64, kind| RulerText::new(RulerUnits::new(per_doc, Ticks::decimal(false)), kind);
    let (picas, mm) = (ruler(1.0 / 12.0, UnitKind::Picas), ruler(25.4 / 72.0, UnitKind::Millimetres));
    let rulers = Some(CanvasRulers::new(picas, mm, Point::ZERO));
    let config = Config { linked: false, bar, rulers, size_unit: SizeUnit::length(picas, mm), bare_lengths, ..plain() };
    let mut h = harness_of(TransformRow::new(BoxState::from_rect(START), 0.0), config);
    // Wide enough that the whole bar is in view.
    h.fixture.room(egui::vec2(1600.0, 400.0)).settle();
    h
}

/// With a rule that reads bare numbers as points in picas, a bare number typed into X or W is in points, one after an
/// operator included, and a typed unit keeps its size. A field in a unit the rule leaves alone, and every field without
/// the rule, reads its own unit.
#[trial]
fn a_hosts_bare_unit_reads_a_number_typed_without_a_unit() {
    let points_for_picas = |shown: UnitKind| (shown == UnitKind::Picas).then_some(UnitKind::Points);
    for bar in [false, true] {
        let mut h = picas_by_millimeters(bar, Some(points_for_picas));
        for label in ["X position", "Width"] {
            for (text, picas) in [("30", 2.5), ("4 pica", 4.0), ("1 pica + 6", 1.5), ("36 pt", 3.0)] {
                h.type_into(label, text);
                let shown = h.number(label);
                assert!(close(shown, picas), "{label} (bar: {bar}), {text}: {shown} picas");
            }
        }
        h.type_into("Height", "20");
        assert!(close(h.number("Height"), 20.0), "millimeters keep their own unit (bar: {bar}): {}", h.number("Height"));
        h.type_into("Angle", "20");
        assert!(close(h.number("Angle"), 20.0), "the angle does not ask the rule (bar: {bar}): {}", h.number("Angle"));

        let mut h = picas_by_millimeters(bar, None);
        h.type_into("X position", "30");
        assert!(close(h.number("X position"), 30.0), "without the rule X reads picas (bar: {bar}): {}", h.number("X position"));
    }
}

/// A rule that names a unit that is neither pixels nor a length leaves the field's unit, and a percentage W reads percent.
#[trial]
fn a_bare_unit_that_is_no_length_and_a_percentage_keep_the_fields_unit() {
    let mut h = picas_by_millimeters(false, Some(|_| Some(UnitKind::Degrees)));
    h.type_into("X position", "30");
    assert!(close(h.number("X position"), 30.0), "{}", h.number("X position"));
    let config = Config { bare_lengths: Some(|_| Some(UnitKind::Points)), ..plain() };
    let mut h = harness_of(TransformRow::new(BoxState::from_rect(START), 0.0), config);
    h.type_into("Width", "50");
    assert!(close(h.number("Width"), 50.0), "{}", h.number("Width"));
}

/// A step the field cannot show moves it by the last decimal it shows instead of leaving it stuck, and a step that is
/// not a positive number keeps the whole unit.
#[trial]
fn a_length_step_too_small_to_show_or_not_positive_still_moves_the_field() {
    let step_with = |length_decimals: Option<fn(UnitKind) -> usize>, rule: fn(UnitKind) -> f64| {
        let config = Config { length_decimals, ..centimeters_by_millimeters(false, Some(rule)) };
        harness_of(TransformRow::new(BoxState::from_rect(START), 0.0), config).stepped("X position", "20", Key::ArrowUp, Modifiers::NONE)
    };
    let whole = step_with(Some(|_| 0), UnitKind::step);
    assert!(close(whole, 1.0), "a field of whole centimeters moves by one: {whole}");
    // A number field rounds a stepped value to 12 decimals.
    for mods in [Modifiers::NONE, Modifiers::ALT] {
        let config = Config { length_decimals: Some(|_| 13), ..centimeters_by_millimeters(false, Some(|_| 1e-13)) };
        let mut h = harness_of(TransformRow::new(BoxState::from_rect(START), 0.0), config);
        let finest = h.stepped("X position", "0", Key::ArrowUp, mods);
        assert!(finest > 0.0, "{mods:?}: a step past the decimals of a stepped value still moves: {finest}");
    }
    for rule in [(|_| 0.0) as fn(UnitKind) -> f64, |_| -0.1, |_| f64::NAN] {
        let kept = step_with(None, rule);
        assert!(close(kept, 1.0), "the field keeps its whole unit: {kept}");
    }
}

/// A step to a multiple nearer than the field's rounding still applies, so the next press goes on from there: in
/// centimeters by Alt's tenth of the host's step, and without a host's step in whole pixels.
#[trial]
fn a_step_shorter_than_the_fields_rounding_does_not_stop_the_field() {
    let pressed_twice = |config: Config, box_: Rect, mods: Modifiers| {
        let mut h = harness_of(TransformRow::new(BoxState::from_rect(box_), 0.0), config);
        let before = h.number("X position");
        let field = h.target("X position");
        h.fixture.click(&field);
        h.fixture.key(Key::ArrowUp, mods).idle(3);
        let first = h.number("X position");
        h.fixture.key(Key::ArrowUp, mods).idle(3);
        (before, first, h.number("X position"))
    };
    // The reference point stands at 100 pt, 3.5278 cm.
    let (before, first, second) = pressed_twice(centimeters_by_millimeters(false, Some(UnitKind::step)), START, Modifiers::ALT);
    assert!(before < first && close(second - first, 0.01), "centimeters: {before}, {first}, {second}");
    // It stands at 100.7 px, shown as 101.
    let shifted = Rect::new(0.7, 0.0, 200.7, 100.0);
    let (before, first, second) = pressed_twice(plain(), shifted, Modifiers::NONE);
    assert!(before < first && close(second - first, 1.0), "whole pixels: {before}, {first}, {second}");
    // It stands less than half a pixel before the end of the range, which the first step reaches.
    let (before, first, second) = pressed_twice(plain(), Rect::new(299_899.7, 0.0, 300_099.7, 100.0), Modifiers::NONE);
    assert!(before < first && first == second, "the end of the range: {before}, {first}, {second}");
}

/// Presses at the end of the range report no edit, also where a turned box reads its skew back with float noise.
#[trial]
fn a_step_at_the_end_of_the_range_reports_no_edit() {
    let mut h = harness();
    h.type_into("Angle", "20");
    h.type_into("Horizontal skew", "89");
    let field = h.target("Horizontal skew");
    h.fixture.click(&field);
    h.host.borrow_mut().events.clear();
    for _ in 0..4 {
        h.fixture.key(Key::ArrowUp, Modifiers::NONE).idle(3);
    }
    assert!(h.host.borrow().events.is_empty(), "{:?}", h.host.borrow().events);
}

/// Up and Down that arrive in one pass both apply, so the field ends where it began.
#[trial]
fn up_and_down_in_one_pass_end_where_they_began() {
    let mut h = harness();
    let before = h.number("X position");
    let field = h.target("X position");
    h.fixture.click(&field);
    h.fixture.frame(vec![key_press(Key::ArrowUp, Modifiers::NONE), key_press(Key::ArrowDown, Modifiers::NONE)]).idle(3);
    let undone: Vec<bool> = h
        .host
        .borrow()
        .events
        .iter()
        .filter_map(|event| match event {
            EditEvent::Set { before: Mixed::Same(before), after, .. } => Some(before != after),
            _ => None,
        })
        .collect();
    assert_eq!(undone, [true, true], "each press is an edit from the value the one before it left");
    assert!(close(h.number("X position"), before), "{} from {before}", h.number("X position"));
}

/// The commits and cancels of `h`'s events.
fn ends(h: &Harness) -> (usize, usize) {
    let host = h.host.borrow();
    let count = |ended: fn(&EditEvent<TransformRow>) -> bool| host.events.iter().filter(|event| ended(event)).count();
    (count(|event| matches!(event, EditEvent::Commit { .. })), count(|event| matches!(event, EditEvent::Cancel { .. })))
}

/// A wheel run that begins in the pass of a step begins from the step's value, so taking the run back keeps the step.
/// The run goes on in the next passes and commits when the wheel rests.
#[trial]
fn a_wheel_run_after_a_step_in_the_same_pass_begins_from_the_step() {
    let mut h = harness();
    let before = h.number("X position");
    let field = h.target("X position");
    h.fixture.click(&field);
    h.fixture.frame(vec![moved(field.center())]);
    h.host.borrow_mut().events.clear();
    h.fixture.frame(vec![key_press(Key::ArrowUp, Modifiers::NONE), wheel_lines(1.0)]).idle(1);
    h.fixture.advance(GESTURE_GAP * 2.0).idle(3);
    assert_eq!(ends(&h), (1, 0), "{:?}", h.host.borrow().events);
    assert!(close(h.number("X position"), before + 2.0), "{} from {before}", h.number("X position"));
    let host = h.host.borrow();
    let stepped = host.events.iter().find_map(|event| match event {
        EditEvent::Set { after, .. } => Some(*after),
        _ => None,
    });
    let began = host.events.iter().find_map(|event| match event {
        EditEvent::Begin { before: Mixed::Same(before), .. } => Some(*before),
        _ => None,
    });
    assert!(stepped.is_some() && began == stepped, "{:?}", host.events);
}

/// A notch in the pass that ends one wheel run begins the next one, and both commit.
#[trial]
fn a_wheel_run_that_begins_as_another_ends_commits() {
    let mut h = harness();
    let before = h.number("X position");
    let field = h.target("X position");
    h.fixture.click(&field);
    h.fixture.frame(vec![moved(field.center())]);
    h.host.borrow_mut().events.clear();
    h.fixture.frame(vec![wheel_lines(1.0)]);
    h.fixture.advance(GESTURE_GAP * 2.0).frame(vec![wheel_lines(1.0)]).idle(1);
    h.fixture.advance(GESTURE_GAP * 2.0).idle(3);
    assert_eq!(ends(&h), (2, 0), "{:?}", h.host.borrow().events);
    assert!(close(h.number("X position"), before + 2.0), "{} from {before}", h.number("X position"));
}

/// An arrow key that ends a wheel run steps from the run's last value, also back to the value the run began from.
#[trial]
fn a_step_that_takes_a_wheel_run_back_applies() {
    let mut h = harness();
    let before = h.number("X position");
    let field = h.target("X position");
    h.fixture.click(&field);
    h.fixture.frame(vec![moved(field.center())]);
    h.host.borrow_mut().events.clear();
    h.fixture.frame(vec![wheel_lines(1.0)]);
    h.fixture.frame(vec![key_press(Key::ArrowDown, Modifiers::NONE)]).idle(3);
    let committed = h.host.borrow().events.iter().find_map(|event| match event {
        EditEvent::Commit { after, .. } => Some(*after),
        _ => None,
    });
    let stepped_from = h.host.borrow().events.iter().find_map(|event| match event {
        EditEvent::Set { before: Mixed::Same(before), .. } => Some(*before),
        _ => None,
    });
    assert!(committed.is_some() && stepped_from == committed, "{:?}", h.host.borrow().events);
    assert!(close(h.number("X position"), before), "{} from {before}", h.number("X position"));
}

/// Two steps in one pass that take a linked side through 0 flip the box and do not leave it collapsed.
#[trial]
fn two_steps_through_zero_in_one_pass_flip_the_box() {
    let mut h = harness();
    h.type_into("Width", "1");
    let field = h.target("Width");
    h.fixture.click(&field);
    h.fixture.frame(vec![key_press(Key::ArrowDown, Modifiers::NONE), key_press(Key::ArrowDown, Modifiers::NONE)]).idle(3);
    assert!(close(h.number("Width"), -1.0), "{}", h.number("Width"));
}

/// A wheel notch that goes on from a step to 0 in the same pass flips the box too.
#[trial]
fn a_wheel_run_through_zero_after_a_step_in_the_same_pass_flips_the_box() {
    let mut h = harness();
    h.type_into("Width", "1");
    let field = h.target("Width");
    h.fixture.click(&field);
    h.fixture.frame(vec![moved(field.center())]);
    h.host.borrow_mut().events.clear();
    h.fixture.frame(vec![key_press(Key::ArrowDown, Modifiers::NONE), wheel_lines(-1.0)]).idle(1);
    h.fixture.advance(GESTURE_GAP * 2.0).idle(3);
    assert_eq!(ends(&h), (1, 0), "{:?}", h.host.borrow().events);
    assert!(close(h.number("Width"), -1.0), "{}", h.number("Width"));
}

/// A W that a step, a typed value or a wheel run left at 0 takes the next value in a later pass, linked and unlinked,
/// and a linked H follows it. Moving the box in between moves the box that comes back.
#[trial]
fn a_width_left_at_zero_opens_again() {
    for linked in [true, false] {
        let mut h = harness();
        h.type_into("Width", "1");
        h.host.borrow_mut().linked = linked;
        h.fixture.idle(1);
        let height = h.number("Height");

        let down = h.stepped("Width", "1", Key::ArrowDown, Modifiers::NONE);
        assert!(close(down, -1.0) && close(h.number("Width"), 0.0), "linked {linked}: a step to 0 applies: {down}");
        h.type_into("X position", "130");
        let field = h.target("Width");
        h.fixture.click(&field);
        h.fixture.key(Key::ArrowUp, Modifiers::NONE).idle(3);
        assert!(close(h.number("Width"), 1.0), "linked {linked}: a step from 0 applies: {}", h.number("Width"));
        assert!(close(h.number("Height"), height), "linked {linked}: H is back at {height}: {}", h.number("Height"));
        assert!(close(h.number("X position"), 130.0), "linked {linked}: the move stays: {}", h.number("X position"));

        h.type_into("Width", "0");
        h.type_into("Width", "50");
        assert!(close(h.number("Width"), 50.0), "linked {linked}: a value typed after 0 applies: {}", h.number("Width"));

        h.type_into("Width", "1");
        for (lines, end) in [(-1.0, 0.0), (-1.0, -1.0)] {
            let over = h.target("Width").center();
            h.fixture.frame(vec![moved(over)]);
            h.fixture.frame(vec![wheel_lines(lines)]).idle(1);
            h.fixture.advance(GESTURE_GAP * 2.0).idle(3);
            assert!(close(h.number("Width"), end), "linked {linked}: a wheel run ends at {end}: {}", h.number("Width"));
        }
    }
}

/// The angle still reads while a side is 0, a step counts from it, and the box opens turned by it.
#[trial]
fn a_flat_box_keeps_its_angle_and_opens_turned() {
    for (linked, side) in [(false, "Width"), (false, "Height"), (true, "Width")] {
        let mut h = harness();
        h.host.borrow_mut().linked = linked;
        h.fixture.idle(1);
        h.type_into("Angle", "30");
        h.type_into(side, "0");
        assert!(close(h.number("Angle"), 30.0), "{side}, linked {linked}: {}", h.number("Angle"));
        let field = h.target("Angle");
        h.fixture.click(&field);
        h.fixture.key(Key::ArrowUp, Modifiers::NONE).idle(3);
        h.type_into(side, "100");
        let parts = h.parts();
        assert!(
            close(parts.angle, 31.0) && close(parts.skew_h, 0.0) && close(parts.h, 1.0) && close(parts.w, 1.0),
            "{side}, linked {linked}: {parts:?}"
        );
    }
}

/// With the link turned on after an unlinked W of 0, a step of H applies to H and leaves W at 0.
#[trial]
fn a_linked_height_does_not_open_a_width_of_zero() {
    let mut h = harness();
    h.host.borrow_mut().linked = false;
    h.fixture.idle(1);
    h.type_into("Width", "0");
    h.host.borrow_mut().linked = true;
    h.fixture.idle(1);
    let field = h.target("Height");
    h.fixture.click(&field);
    h.fixture.key(Key::ArrowUp, Modifiers::NONE).idle(3);
    assert!(close(h.number("Width"), 0.0), "{}", h.number("Width"));
    assert!(close(h.number("Height"), 101.0), "{}", h.number("Height"));
    h.type_into("Height", "0");
    h.type_into("Height", "50");
    assert!(close(h.number("Width"), 0.0) && close(h.number("Height"), 50.0), "{}, {}", h.number("Width"), h.number("Height"));
}

/// A reference point picked while W is 0 leaves the flat box where it is, and W opens the box from that point.
#[trial]
fn a_reference_point_picked_on_a_flat_box_keeps_the_way_back() {
    let mut h = harness_of(TransformRow::new(BoxState::from_rect(START), 0.0), Config { bar: true, ..plain() });
    h.fixture.room(egui::vec2(1600.0, 400.0)).settle();
    h.host.borrow_mut().linked = false;
    h.fixture.idle(1);
    h.type_into("Width", "0");
    let flat = h.row().state;
    let grid = h.target("Reference point").rect;
    h.fixture.click_at(grid.min + grid.size() / 6.0).settle();
    let picked = h.row().state;
    assert_eq!((picked.quad, picked.pivot), (flat.quad, Point::new(100.0, 0.0)), "the pick moves the reference point only");
    h.type_into("Width", "100");
    assert!(close(h.parts().w, 1.0) && h.row().state.quad[0].distance(Point::new(100.0, 0.0)) < 1e-6, "{:?}", h.row());
}

/// A reference point picked while W of a perspective box is 0 leaves the flat box where it is: a perspective box would
/// flatten to another line from the picked point. H and the angle then edit that flat box, and W opens the box from the
/// point.
#[trial]
fn a_reference_point_picked_on_a_flat_perspective_box_leaves_its_line() {
    let quad = [Point::ZERO, Point::new(200.0, 0.0), Point::new(160.0, 100.0), Point::new(40.0, 100.0)];
    let row = TransformRow::new(BoxState::new(quad, Point::new(100.0, 62.5)), 0.0);
    let mut h = harness_of(row, Config { bar: true, ..plain() });
    h.fixture.room(egui::vec2(1600.0, 400.0)).settle();
    h.host.borrow_mut().linked = false;
    h.fixture.idle(1);
    let line = |h: &Harness, bottom: Point, why: &str| {
        let top = Point::new(100.0, 0.0);
        let quad = h.row().state.quad;
        assert!(quad.iter().zip([top, top, bottom, bottom]).all(|(at, to)| at.distance(to) < 1e-6), "{why}: {quad:?}");
    };
    h.type_into("Width", "0");
    line(&h, Point::new(100.0, 100.0), "W of 0 flattens the box to its middle line");
    let grid = h.target("Reference point").rect;
    h.fixture.click_at(grid.min + grid.size() / 6.0).settle();
    assert!(h.row().state.pivot.distance(Point::new(100.0, 0.0)) < 1e-6, "{:?}", h.row().state.pivot);
    line(&h, Point::new(100.0, 100.0), "the pick leaves the flat box");
    h.type_into("Height", "50");
    line(&h, Point::new(100.0, 50.0), "H scales the flat box evenly");
    h.type_into("Height", "0");
    h.type_into("Height", "50");
    line(&h, Point::new(100.0, 50.0), "H opens on the same line while W stays 0");
    h.type_into("Angle", "90");
    line(&h, Point::new(50.0, 0.0), "the angle turns the flat box");
    h.type_into("Width", "100");
    let quad = h.row().state.quad;
    assert!(quad[0].distance(Point::new(100.0, 0.0)) < 1e-6 && quad[1].distance(Point::new(100.0, 200.0)) < 1e-6, "{quad:?}");
}

/// After a pick and a change of H, a step of the angle turns the flat line of a lopsided perspective box by that step.
#[trial]
fn a_step_of_the_angle_turns_a_flat_perspective_line_by_the_step() {
    let quad = [Point::ZERO, Point::new(200.0, 0.0), Point::new(150.0, 120.0), Point::new(40.0, 80.0)];
    let mut h = harness_of(TransformRow::new(BoxState::new(quad, Point::new(100.0, 50.0)), 0.0), Config { bar: true, ..plain() });
    h.fixture.room(egui::vec2(1600.0, 400.0)).settle();
    h.host.borrow_mut().linked = false;
    h.fixture.idle(1);
    h.type_into("Width", "0");
    // The middle of the right side, which the flat line has elsewhere than the open box.
    let grid = h.target("Reference point").rect;
    h.fixture.click_at(egui::pos2(grid.max.x - grid.width() / 6.0, grid.center().y)).settle();
    h.type_into("Height", "50");
    let line = |h: &Harness| {
        let quad = h.row().state.quad;
        let along = quad[3] - quad[0];
        // The slanted top and bottom lie along the line, not across it.
        let on_line = |at: &Point| along.cross(*at - quad[0]).abs() < 1e-6 * along.hypot();
        assert!(along.hypot() > 1.0 && quad.iter().all(on_line), "{quad:?}");
        along.atan2().to_degrees()
    };
    let (before, angle) = (line(&h), h.number("Angle"));
    h.type_into("Angle", &format!("{}", angle.round() + 10.0));
    let turned = h.number("Angle") - angle;
    // The angle shows two decimals.
    assert!(turned > 5.0 && (line(&h) - before - turned).abs() < 0.02, "{} against {turned}", line(&h) - before);
}

/// A W that opens from a reference point picked while both sides were 0 runs from that point, with H still 0.
#[trial]
fn a_width_opens_from_the_point_picked_on_a_box_with_no_size() {
    let mut h = harness_of(TransformRow::new(BoxState::from_rect(START), 0.0), Config { bar: true, ..plain() });
    h.fixture.room(egui::vec2(1600.0, 400.0)).settle();
    h.host.borrow_mut().linked = false;
    h.fixture.idle(1);
    h.type_into("Width", "0");
    h.type_into("Height", "0");
    let grid = h.target("Reference point").rect;
    h.fixture.click_at(grid.min + grid.size() / 6.0).settle();
    h.type_into("Width", "100");
    let (left, right) = (Point::new(100.0, 50.0), Point::new(300.0, 50.0));
    let quad = h.row().state.quad;
    assert!(quad.iter().zip([left, right, right, left]).all(|(at, to)| at.distance(to) < 1e-6), "{quad:?}");
}

/// A flat box that the app moves still opens with its angle, where the app put it.
#[trial]
fn a_flat_box_moved_by_the_host_opens_where_it_is() {
    for linked in [false, true] {
        let mut h = harness();
        h.host.borrow_mut().linked = linked;
        h.fixture.idle(1);
        h.type_into("Angle", "30");
        h.type_into("Width", "0");
        let moved = h.row().state.moved(Vec2::new(13.3, -7.1));
        h.host.borrow_mut().row.state = moved;
        h.fixture.idle(1);
        assert!(close(h.number("Angle"), 30.0), "linked {linked}: {}", h.number("Angle"));
        h.type_into("Width", "50");
        let parts = h.parts();
        assert!(close(parts.w, 0.5) && close(parts.angle, 30.0), "linked {linked}: {parts:?}");
        assert!(h.row().state.pivot.distance(moved.pivot) < 1e-6, "linked {linked}: {:?}", h.row().state.pivot);
    }
    // A reference point far from a small box: the move rounds as much as the point's coordinates do.
    let row = TransformRow::new(BoxState::new(BoxState::from_rect(Rect::new(0.0, 0.0, 2.0, 1.0)).quad, Point::new(0.3, 50_000.7)), 0.0);
    let mut h = harness_of(row, plain());
    h.host.borrow_mut().linked = false;
    h.fixture.idle(1);
    h.type_into("Width", "0");
    let moved = h.row().state.moved(Vec2::new(13.3, -7.1));
    h.host.borrow_mut().row.state = moved;
    h.fixture.idle(1);
    h.type_into("Width", "50");
    assert!(close(h.parts().w, 0.5), "{:?}", h.parts());
}

/// A box that the app collapses to a point elsewhere, after a flat box opened, does not read as that flat box: its angle
/// and size are not known.
#[trial]
fn a_box_collapsed_by_the_host_is_not_an_earlier_flat_box() {
    let mut h = harness();
    h.type_into("Angle", "30");
    h.type_into("Width", "0");
    h.type_into("Width", "50");
    assert!(close(h.number("Angle"), 30.0), "{}", h.number("Angle"));
    let point = Point::new(20.0, 10.0);
    h.host.borrow_mut().row.state = BoxState::new([point; 4], point);
    h.fixture.idle(1);
    assert!(close(h.number("Angle"), 0.0), "{}", h.number("Angle"));
}

/// A box that opened again and that the app's Undo makes flat once more opens another time, also when a reference point
/// was picked on the open box.
#[trial]
fn a_box_made_flat_again_by_an_undo_opens_again() {
    for pick in [false, true] {
        let mut h = harness_of(TransformRow::new(BoxState::from_rect(START), 0.0), Config { bar: true, ..plain() });
        h.fixture.room(egui::vec2(1600.0, 400.0)).settle();
        h.type_into("Width", "0");
        let flat = h.row();
        h.type_into("Width", "1");
        // A wheel run that passes through 0 does not take the place of the committed flat box.
        h.type_into("X position", "130");
        // The focused field takes the wheel wherever the pointer is, so W takes the focus from X first.
        let field = h.target("Width");
        h.fixture.click(&field);
        h.fixture.frame(vec![moved(field.center())]);
        h.fixture.frame(vec![wheel_lines(-1.0)]);
        h.fixture.frame(vec![wheel_lines(-1.0)]).idle(1);
        h.fixture.advance(GESTURE_GAP * 2.0).idle(3);
        assert!(close(h.number("Width"), -1.0), "pick {pick}: {}", h.number("Width"));
        if pick {
            let grid = h.target("Reference point").rect;
            h.fixture.click_at(grid.min + grid.size() / 6.0).settle();
        }
        h.host.borrow_mut().row = flat;
        h.fixture.idle(1);
        assert!(close(h.number("Width"), 0.0), "pick {pick}: {}", h.number("Width"));
        h.type_into("Width", "25");
        assert!(close(h.parts().w, 0.25) && close(h.parts().h, 0.25), "pick {pick}: {:?}", h.parts());
    }
}

/// The fields of an app that keeps the whole row open a flat box after they were hidden, after they showed another edit
/// target, and in the bar when the panel form left it flat.
#[trial]
fn a_flat_row_the_app_keeps_opens_wherever_it_shows_again() {
    let start = TransformRow::new(BoxState::from_rect(START), 0.0);
    let other = TransformRow::new(BoxState::from_rect(Rect::new(300.0, 50.0, 420.0, 130.0)), 0.0);
    for way in ["hidden", "another edit target", "the bar"] {
        let mut h = harness_of(start, Config { keeps_row: true, ..plain() });
        h.fixture.room(egui::vec2(1600.0, 400.0)).settle();
        h.host.borrow_mut().edit_target = Some(0);
        h.fixture.idle(1);
        h.type_into("Angle", "30");
        h.type_into("Width", "0");
        let flat = h.row();
        {
            let mut host = h.host.borrow_mut();
            match way {
                "another edit target" => (host.row, host.edit_target) = (other, Some(1)),
                _ => host.hidden = true,
            }
        }
        h.fixture.idle(3);
        {
            let mut host = h.host.borrow_mut();
            (host.row, host.edit_target, host.hidden) = (flat, Some(0), false);
            host.bar = way == "the bar";
        }
        h.fixture.idle(3);
        assert!(close(h.number("Angle"), 30.0) && close(h.number("Width"), 0.0), "{way}: {}, {}", h.number("Angle"), h.number("Width"));
        h.type_into("Width", "50");
        let parts = h.parts();
        assert!(close(parts.w, 0.5) && close(parts.h, 0.5) && close(parts.angle, 30.0), "{way}: {parts:?}");
    }
}

/// Of two flat boxes at one point, each opens with its own angle after the app's Undo and Redo put its row back.
#[trial]
fn each_flat_row_an_undo_puts_back_opens_with_its_own_angle() {
    let mut h = harness_of(TransformRow::new(BoxState::from_rect(START), 0.0), Config { keeps_row: true, ..plain() });
    h.type_into("Width", "0");
    let level = h.row();
    h.type_into("Width", "50");
    h.type_into("Angle", "30");
    h.type_into("Width", "0");
    let turned = h.row();
    for (row, angle) in [(level, 0.0), (turned, 30.0), (level, 0.0)] {
        h.host.borrow_mut().row = row;
        h.fixture.idle(3);
        assert!(close(h.number("Angle"), angle), "{angle}: {}", h.number("Angle"));
        h.type_into("Width", "25");
        let parts = h.parts();
        assert!(close(parts.w, 0.25) && close(parts.h, 0.25) && close(parts.angle, angle), "{angle}: {parts:?}");
    }
}

/// A flat row that the app moves while the fields are hidden opens at its new place, and one whose box the app replaces
/// reads the new box.
#[trial]
fn a_kept_flat_row_follows_a_move_and_not_another_box() {
    for replaced in [false, true] {
        let mut h = harness_of(TransformRow::new(BoxState::from_rect(START), 0.0), Config { linked: false, keeps_row: true, ..plain() });
        h.type_into("Angle", "30");
        h.type_into("Width", "0");
        h.host.borrow_mut().hidden = true;
        h.fixture.idle(3);
        let flat = h.row().state;
        let next = if replaced { BoxState::from_rect(START) } else { flat.moved(Vec2::new(13.3, -7.1)) };
        {
            let mut host = h.host.borrow_mut();
            (host.row.state, host.hidden) = (next, false);
        }
        h.fixture.idle(3);
        let (width, angle) = if replaced { (100.0, 0.0) } else { (0.0, 30.0) };
        assert!(close(h.number("Width"), width) && close(h.number("Angle"), angle), "{replaced}: {}, {}", h.number("Width"), h.number("Angle"));
        h.type_into("Width", "50");
        let parts = h.parts();
        assert!(close(parts.w, 0.5) && close(parts.h, 1.0) && close(parts.angle, angle), "{replaced}: {parts:?}");
        assert!(h.row().state.pivot.distance(next.pivot) < 1e-6, "{replaced}: {:?}", h.row().state.pivot);
    }
}

/// A flat row that the app turns and moves while the fields are hidden opens as the open box would have turned, and it
/// still reads as typed.
#[trial]
fn a_kept_flat_row_turned_while_hidden_opens_turned() {
    let mut h = harness_of(TransformRow::new(BoxState::from_rect(START), 0.0), Config { linked: false, keeps_row: true, ..plain() });
    h.type_into("Angle", "30");
    h.type_into("Width", "0");
    h.host.borrow_mut().hidden = true;
    h.fixture.idle(3);
    {
        let mut host = h.host.borrow_mut();
        (host.row.state, host.hidden) = (host.row.state.turned_about_pivot(40f64.to_radians()).moved(Vec2::new(13.3, -7.1)), false);
    }
    h.fixture.idle(3);
    assert!(close(h.number("Width"), 0.0) && close(h.number("Angle"), 70.0), "{}, {}", h.number("Width"), h.number("Angle"));
    h.type_into("Width", "50");
    let parts = h.parts();
    assert!(close(parts.w, 0.5) && close(parts.h, 1.0) && close(parts.angle, 70.0), "{parts:?}");
    assert!(h.row().typed);
}

/// A kept flat row whose V skew the app changes is read as the box alone: the open box was read with another skew. It does
/// not open as the last flat box the fields left either, which has that skew at the same point.
#[trial]
fn a_kept_flat_row_with_another_vertical_skew_stays_flat() {
    let mut h = harness_of(TransformRow::new(BoxState::from_rect(START), 0.0), Config { keeps_row: true, ..plain() });
    h.type_into("Width", "0");
    let flat = h.row();
    h.type_into("Width", "50");
    h.type_into("Vertical skew", "5");
    h.type_into("Width", "0");
    let skewed = h.row();
    assert!(close(skewed.skew_v, 5.0), "{skewed:?}");
    {
        let mut host = h.host.borrow_mut();
        host.row = flat;
        host.row.skew_v = skewed.skew_v;
    }
    h.fixture.idle(3);
    h.type_into("Width", "50");
    assert_eq!(h.row().state, flat.state);
}

fn same_box(got: &BoxState, want: &BoxState) -> bool {
    got.pivot.distance(want.pivot) < 1e-6 && got.quad.iter().zip(&want.quad).all(|(got, want)| got.distance(*want) < 1e-6)
}

/// `state` with every corner `k` times as far from the reference point.
fn scaled_evenly(state: &BoxState, k: f64) -> BoxState {
    BoxState::new(state.quad.map(|corner| state.pivot + (corner - state.pivot) * k), state.pivot)
}

/// A flat box that the app turns opens turned, and one that it scales opens with its other side scaled.
#[trial]
fn a_flat_box_turned_or_scaled_by_the_host_opens_as_the_app_left_it() {
    for (flat, other) in [("Width", "Height"), ("Height", "Width")] {
        let mut h = harness();
        h.host.borrow_mut().linked = false;
        h.fixture.idle(1);
        h.type_into("Angle", "30");
        h.type_into(flat, "0");
        let turned = h.row().state.turned_about_pivot(40f64.to_radians()).moved(Vec2::new(13.3, -7.1));
        h.host.borrow_mut().row.state = turned;
        h.fixture.idle(1);
        assert!(close(h.number("Angle"), 70.0) && close(h.number(other), 100.0), "{flat}: {} at {}", h.number(other), h.number("Angle"));
        let scaled = scaled_evenly(&turned, 2.0);
        h.host.borrow_mut().row.state = scaled;
        h.fixture.idle(1);
        assert!(close(h.number("Angle"), 70.0) && close(h.number(other), 200.0), "{flat}: {} at {}", h.number(other), h.number("Angle"));
        h.type_into(flat, "50");
        let (w, height) = if flat == "Width" { (0.5, 2.0) } else { (2.0, 0.5) };
        let want = BoxState::from_rect(START).scaled_about_pivot(w, height).turned_about_pivot(70f64.to_radians()).moved(Vec2::new(13.3, -7.1));
        assert!(same_box(&h.row().state, &want), "{flat}: {:?} for {want:?}", h.row().state);
    }
}

/// A flat perspective box that the app scales evenly opens with its shape at that size.
#[trial]
fn a_flat_perspective_box_scaled_by_the_host_opens_at_that_size() {
    let quad = [Point::new(50.0, 0.0), Point::new(150.0, 0.0), Point::new(200.0, 100.0), Point::new(0.0, 100.0)];
    let start = BoxState::new(quad, Point::new(60.0, 50.0));
    let mut h = harness_of(TransformRow::new(start, 0.0), plain());
    h.host.borrow_mut().linked = false;
    h.fixture.idle(1);
    assert!(close(h.number("Width"), 100.0), "W reads the bottom: {}", h.number("Width"));
    h.type_into("Width", "0");
    let scaled = scaled_evenly(&h.row().state, 2.0);
    h.host.borrow_mut().row.state = scaled;
    h.fixture.idle(1);
    h.type_into("Width", "200");
    let want = scaled_evenly(&start, 2.0);
    assert!(same_box(&h.row().state, &want), "{:?} for {want:?}", h.row().state);
}

/// A reference point that the app moves along a flat box leaves the open box where it was, and W opens it about the new
/// point.
#[trial]
fn a_flat_box_whose_reference_point_the_host_moves_opens_about_it() {
    let mut h = harness();
    h.host.borrow_mut().linked = false;
    h.fixture.idle(1);
    h.type_into("Angle", "30");
    let open = h.row().state;
    h.type_into("Width", "0");
    let flat = h.row().state;
    let pivot = flat.quad[0].lerp(flat.quad[3], 0.25);
    h.host.borrow_mut().row.state = BoxState::new(flat.quad, pivot);
    h.fixture.idle(1);
    assert!(close(h.number("Angle"), 30.0), "{}", h.number("Angle"));
    h.type_into("Width", "100");
    assert!(same_box(&h.row().state, &BoxState::new(open.quad, pivot)), "{:?}", h.row().state);
}

/// Every flat box that edits left opens as it was when the app's Undo or Redo shows it again, not only the last one.
#[trial]
fn each_earlier_flat_box_opens_as_it_was_after_an_undo() {
    for linked in [true, false] {
        let mut h = harness();
        h.host.borrow_mut().linked = linked;
        h.fixture.idle(1);
        h.type_into("Width", "0");
        let first = h.row();
        h.type_into("Width", "50");
        h.type_into("X position", "130");
        h.type_into("Angle", "30");
        h.type_into("Width", "0");
        let second = h.row();
        for (row, angle) in [(first, 0.0), (second, 30.0), (first, 0.0)] {
            h.host.borrow_mut().row = row;
            h.fixture.idle(1);
            assert!(close(h.number("Width"), 0.0) && close(h.number("Angle"), angle), "linked {linked}: {} for {angle}", h.number("Angle"));
        }
        h.type_into("Width", "25");
        let parts = h.parts();
        let height = if linked { 0.25 } else { 1.0 };
        assert!(close(parts.w, 0.25) && close(parts.h, height) && close(parts.angle, 0.0), "linked {linked}: {parts:?}");
    }
}

/// A flat box that the app turns past a quarter turn stays mirrored in the side that was, at the angle it was turned to,
/// both for an app that keeps the whole row and for one that keeps its box and V skew only.
#[trial]
fn a_mirrored_flat_box_turned_by_the_host_stays_mirrored_in_the_same_side() {
    for (mirrored, flat, keeps_row, from, turn) in
        [("Width", "Height", false, "10", 100.0), ("Width", "Height", true, "110", -100.0), ("Height", "Width", true, "10", 100.0)]
    {
        let case = format!("{mirrored} mirrored at {from}, turned by {turn}, keeps the row {keeps_row}");
        let config = Config { linked: false, keeps_row, ..plain() };
        let mut h = harness_of(TransformRow::new(BoxState::from_rect(START), 0.0), config);
        h.type_into("Angle", from);
        h.type_into(mirrored, "-100");
        let open = h.row().state;
        h.type_into(flat, "0");
        let turned = h.row().state.turned_about_pivot(f64::to_radians(turn));
        h.host.borrow_mut().row.state = turned;
        h.fixture.idle(3);
        let angle = from.parse::<f64>().expect("an angle") + turn;
        assert!(close(h.number(mirrored), -100.0) && close(h.number(flat), 0.0), "{case}: {}, {}", h.number(mirrored), h.number(flat));
        assert!(close(h.number("Angle"), angle), "{case}: {}", h.number("Angle"));
        h.type_into(flat, "50");
        let (w, height) = if flat == "Width" { (0.5, 1.0) } else { (1.0, 0.5) };
        let want = open.scaled_about_pivot(w, height).turned_about_pivot(f64::to_radians(turn));
        assert!(same_box(&h.row().state, &want), "{case}: {:?} for {want:?}", h.row().state);
        if keeps_row {
            assert!(close(h.number(mirrored), -100.0) && close(h.number(flat), 50.0), "{case}: {}, {}", h.number(mirrored), h.number(flat));
            assert!(close(h.number("Angle"), angle), "{case}: {}", h.number("Angle"));
        }
    }
}

/// A flat box that the app moved opens where it is after the app showed an open box, or an earlier flat one, and its Undo
/// came back.
#[trial]
fn a_flat_box_moved_by_the_host_opens_after_another_box_and_an_undo() {
    for (between, width) in [("an open box", 100.0), ("an earlier flat box", 0.0)] {
        let mut h = harness();
        h.type_into("Width", "0");
        let earlier = h.row();
        h.type_into("Width", "100");
        h.type_into("Angle", "30");
        h.type_into("Width", "0");
        let mut moved = h.row();
        moved.state = moved.state.moved(Vec2::new(13.3, -7.1));
        h.host.borrow_mut().row = moved;
        h.fixture.idle(3);
        let open = TransformRow::new(BoxState::from_rect(START), 0.0);
        h.host.borrow_mut().row = if between == "an open box" { open } else { earlier };
        h.fixture.idle(3);
        assert!(close(h.number("Width"), width) && close(h.number("Angle"), 0.0), "{between}: {}", h.number("Width"));
        h.host.borrow_mut().row = moved;
        h.fixture.idle(3);
        assert!(close(h.number("Angle"), 30.0), "{between}: {}", h.number("Angle"));
        h.type_into("Width", "50");
        let parts = h.parts();
        assert!(close(parts.w, 0.5) && close(parts.h, 0.5) && close(parts.angle, 30.0), "{between}: {parts:?}");
        assert!(h.row().state.pivot.distance(moved.state.pivot) < 1e-6, "{between}: {:?}", h.row().state.pivot);
    }
}

/// The app shows the flat box that an ended gesture left for some passes, and its Undo then goes back to an earlier flat
/// box: that one opens as it was.
#[trial]
fn an_undo_some_passes_after_the_app_ended_a_gesture_finds_the_earlier_flat_box() {
    let mut h = harness();
    h.type_into("Width", "0");
    let flat = h.row();
    h.type_into("Width", "1");
    h.type_into("X position", "130");
    h.type_into("Angle", "30");
    wheel_ended_by_the_app(&mut h, &[-1.0], 0.0, None);
    h.fixture.idle(3);
    let left = h.row();
    assert!(close(h.number("Angle"), 30.0), "the box the gesture left: {}", h.number("Angle"));
    for (row, angle) in [(flat, 0.0), (left, 30.0), (flat, 0.0)] {
        h.host.borrow_mut().row = row;
        h.fixture.idle(3);
        assert!(close(h.number("Angle"), angle), "{} for {angle}", h.number("Angle"));
    }
    h.type_into("Width", "25");
    let parts = h.parts();
    assert!(close(parts.w, 0.25) && close(parts.h, 0.25) && close(parts.angle, 0.0), "{parts:?}");
}

/// A negative W or H mirrors a box turned beyond a quarter turn in place, as it does a less turned one: the fields keep
/// the typed sign and the angle, and a positive value brings the box back.
#[trial]
fn a_negative_length_mirrors_a_box_in_place_at_any_angle() {
    for angle in ["30", "90", "100", "-135"] {
        for (label, w, height) in [("Width", -1.0, 1.0), ("Height", 1.0, -1.0)] {
            let mut h = harness_of(TransformRow::new(BoxState::from_rect(START), 0.0), Config { keeps_row: true, ..plain() });
            h.type_into("Angle", angle);
            let before = h.row().state;
            h.type_into(label, "-100");
            let mirrored = before.scaled_about_pivot(w, height);
            assert!(same_box(&h.row().state, &mirrored), "{label} at {angle}: {:?} for {mirrored:?}", h.row().state);
            let shown = [h.number("Width"), h.number("Height")];
            assert!(close(shown[0], 100.0 * w) && close(shown[1], 100.0 * height), "{label} at {angle}: {shown:?}");
            assert!(close(h.number("Angle"), angle.parse().expect("an angle")), "{label} at {angle}: {}", h.number("Angle"));
            // Turned to where the signs read as typed anyway, and back.
            h.type_into("Angle", "10");
            h.type_into("Angle", angle);
            assert!(close(h.number(label), -100.0) && same_box(&h.row().state, &mirrored), "{label} at {angle}, turned: {}", h.number(label));
            h.type_into(label, "100");
            assert!(same_box(&h.row().state, &before), "{label} at {angle}, back: {:?}", h.row().state);
        }
    }
}

/// The side that opens mirrored with the typed one mirrors the box in place too, beyond a quarter turn.
#[trial]
fn a_flat_box_opens_mirrored_in_place_beyond_a_quarter_turn() {
    let pixels = RulerText::new(RulerUnits::new(1.0, Ticks::decimal(true)), UnitKind::Pixels);
    let config = Config { size_unit: SizeUnit::length(pixels, pixels), length_decimals: Some(|_| 8), keeps_row: true, ..plain() };
    let mut h = harness_of(TransformRow::new(BoxState::from_rect(START), 0.0), config);
    h.type_into("Angle", "100");
    let before = h.row().state;
    h.type_into("Width", "-0.00000001");
    h.type_into("Height", "50");
    let want = before.scaled_about_pivot(-0.5, 0.5);
    assert!(same_box(&h.row().state, &want), "{:?} for {want:?}", h.row().state);
    assert!(close(h.number("Width"), -100.0) && close(h.number("Angle"), 100.0), "{} at {}", h.number("Width"), h.number("Angle"));
}

/// A length too small to scale the box back up from is applied as it is, typed or stepped to from 0, and the box still
/// opens from the size it had.
#[trial]
fn a_length_next_to_zero_applies_and_opens_again() {
    let pixels = RulerText::new(RulerUnits::new(1.0, Ticks::decimal(true)), UnitKind::Pixels);
    for linked in [false, true] {
        let config = Config { size_unit: SizeUnit::length(pixels, pixels), length_decimals: Some(|_| 8), length_steps: Some(|_| 1e-8), ..plain() };
        let mut h = harness_of(TransformRow::new(BoxState::from_rect(START), 0.0), config);
        h.host.borrow_mut().linked = linked;
        h.fixture.idle(1);
        let tiny = |h: &Harness, why: &str| {
            let quad = h.row().state.quad;
            let (shown, side) = (h.number("Width"), quad[0].distance(quad[1]));
            assert!((shown - 1e-8).abs() < 1e-12 && (side - 1e-8).abs() < 1e-12, "linked {linked}, {why}: {shown}, {side}");
        };
        h.type_into("Width", "0.00000001");
        tiny(&h, "typed");
        h.stepped("Width", "0", Key::ArrowUp, Modifiers::NONE);
        tiny(&h, "stepped from 0");
        h.type_into("Width", "200");
        let parts = h.parts();
        assert!(close(parts.w, 1.0) && close(parts.h, 1.0), "linked {linked}: {parts:?}");
    }
}

/// The side that follows a linked length next to 0 keeps its sign, and so does the box it opens to: W typed negative
/// stays negative when H is typed, and a mirrored box, along W or along H, does not turn.
#[trial]
fn a_linked_side_next_to_zero_keeps_its_sign() {
    let pixels = RulerText::new(RulerUnits::new(1.0, Ticks::decimal(true)), UnitKind::Pixels);
    let mirrored_first = [("Height", "-100"), ("Width", "-0.00000001")];
    for typed in [[("Width", "-0.00000001"), ("Height", "0")], [("Width", "-200"), ("Height", "0")], mirrored_first] {
        let config = Config { size_unit: SizeUnit::length(pixels, pixels), length_decimals: Some(|_| 8), ..plain() };
        let mut h = harness_of(TransformRow::new(BoxState::from_rect(START), 0.0), config);
        for (field, text) in typed {
            h.type_into(field, text);
        }
        h.type_into("Height", "0.00000003");
        let (w, height) = (h.number("Width"), h.number("Height"));
        assert!((w + 6e-8).abs() < 1e-12 && (height - 3e-8).abs() < 1e-12, "{typed:?} next to 0: {w}, {height}");
        h.type_into("Height", "50");
        let parts = h.parts();
        assert!(close(parts.w, -0.5) && close(parts.h, 0.5) && close(parts.angle, 0.0), "{typed:?} opened: {parts:?}");
    }
}

/// Focuses W, which then takes the wheel, turns the wheel by `notches`, checks that W reads `left`, and has the app end
/// the turn, which restores no row: the app then holds `undone`, or without it the row the turn left.
fn wheel_ended_by_the_app(h: &mut Harness, notches: &[f32], left: f64, undone: Option<TransformRow>) {
    let field = h.target("Width");
    h.fixture.click(&field);
    h.fixture.frame(vec![moved(field.center())]);
    for notch in notches {
        h.fixture.frame(vec![wheel_lines(*notch)]);
    }
    h.fixture.idle(1);
    assert!(close(h.number("Width"), left), "the wheel leaves W at {left}: {}", h.number("Width"));
    craft_ui::runtime::edit::cancel_all(h.fixture.ctx(), CancelReason::UndoDuringGesture);
    if let Some(undone) = undone {
        h.host.borrow_mut().row = undone;
    }
    h.fixture.frame(Vec::new());
    let last = h.host.borrow().events.last().cloned();
    assert!(matches!(last, Some(EditEvent::Cancel { before: None, .. })), "the app's end restores nothing: {last:?}");
}

/// A box that a gesture left flat opens from the size it had after the app ended the gesture without restoring a row.
#[trial]
fn a_flat_box_left_by_a_gesture_the_app_ended_opens_again() {
    let mut h = harness();
    h.type_into("Width", "1");
    wheel_ended_by_the_app(&mut h, &[-1.0], 0.0, None);
    h.fixture.idle(3);
    h.type_into("Width", "25");
    assert!(close(h.parts().w, 0.25) && close(h.parts().h, 0.25), "{:?}", h.parts());
}

/// An earlier flat box that the app shows again after it ended a gesture opens as it was: also when the gesture passed
/// through 0, when it ended at 0 at another place and the app put back the row from before it, and when it left the box
/// flat at the same point with a mirrored W.
#[trial]
fn an_earlier_flat_box_opens_as_it_was_after_the_app_ended_a_gesture() {
    for (width, x, notches, left, put_back) in
        [("1", "130", &[-1.0, -1.0][..], -1.0, false), ("1", "130", &[-1.0][..], 0.0, true), ("-1", "100", &[1.0][..], 0.0, false)]
    {
        let mut h = harness();
        h.type_into("Width", "0");
        let flat = h.row();
        h.type_into("Width", width);
        h.type_into("X position", x);
        let before = h.row();
        wheel_ended_by_the_app(&mut h, notches, left, (!put_back).then_some(flat));
        if put_back {
            h.host.borrow_mut().row = before;
            h.fixture.idle(3);
            h.host.borrow_mut().row = flat;
        }
        h.fixture.idle(3);
        assert!(close(h.number("Width"), 0.0), "from {width} at {x}: {}", h.number("Width"));
        h.type_into("Height", "25");
        assert!(close(h.parts().w, 0.25) && close(h.parts().h, 0.25), "from {width} at {x}: {:?}", h.parts());
    }
}

/// A host whose start box follows the row leaves W no length to read a length against at 0: the box stays flat.
#[trial]
fn a_length_against_a_start_box_of_no_width_leaves_the_box_flat() {
    let host = Rc::new(RefCell::new(TransformRow::new(BoxState::from_rect(START), 0.0)));
    let shown = Rc::clone(&host);
    let mut linked = false;
    let pixels = RulerText::new(RulerUnits::new(1.0, Ticks::decimal(true)), UnitKind::Pixels);
    let mut fixture = Fixture::new(move |ui| {
        let row = &mut *shown.borrow_mut();
        let start = Rect::from_points(row.state.quad[0], row.state.quad[2]);
        TransformFields::new("Transform", Bind::bound(row), start, Bind::bound(&mut linked)).size_unit(SizeUnit::length(pixels, pixels)).show(ui);
    });
    fixture.settle();
    for text in ["0", "50"] {
        let width = fixture.by_label("Width").expect("the fields show Width");
        fixture.click(&width);
        fixture.key(Key::A, Modifiers::COMMAND);
        fixture.type_text(text);
        fixture.key(Key::Enter, Modifiers::NONE);
        fixture.idle(3);
        let quad = host.borrow().state.quad;
        assert!(close(quad[0].distance(quad[1]), 0.0), "{text}: {quad:?}");
    }
}

/// Against a start box of no width a percentage scales the width the box has, and one typed after 0 opens it.
#[trial]
fn a_percentage_against_a_start_box_of_no_width_scales_the_boxs_own_width() {
    let start = Rect::new(0.0, 0.0, 0.0, 100.0);
    let mut h = harness_of(TransformRow::new(BoxState::from_rect(START), 0.0), Config { start, linked: false, ..plain() });
    for (text, width) in [("50", 100.0), ("0", 0.0), ("50", 50.0)] {
        h.type_into("Width", text);
        let quad = h.row().state.quad;
        assert!(close(quad[0].distance(quad[1]), width), "{text} % gives {width}: {quad:?}");
    }
}

/// A W set to 0 on its own stays 0 when H opens, also when W's start box has no width and its unit became a length.
#[trial]
fn a_width_set_to_zero_alone_stays_when_the_height_opens_in_another_unit() {
    let row = Rc::new(RefCell::new(TransformRow::new(BoxState::from_rect(START), 0.0)));
    let lengths = Rc::new(RefCell::new(false));
    let (shown, unit) = (Rc::clone(&row), Rc::clone(&lengths));
    let px = RulerText::new(RulerUnits::pixels(), UnitKind::Pixels);
    let mut linked = false;
    let mut fixture = Fixture::new(move |ui| {
        let size = if *unit.borrow() { SizeUnit::length(px, px) } else { SizeUnit::default() };
        let start = Rect::new(0.0, 0.0, 0.0, 100.0);
        TransformFields::new("Transform", Bind::bound(&mut *shown.borrow_mut()), start, Bind::bound(&mut linked)).size_unit(size).show(ui);
    });
    fixture.settle();
    for (label, text, length) in [("Width", "0", false), ("Height", "0", true), ("Height", "50", true)] {
        *lengths.borrow_mut() = length;
        fixture.idle(1);
        let field = fixture.by_label(label).expect("the fields show the side");
        fixture.click(&field);
        fixture.key(Key::A, Modifiers::COMMAND);
        fixture.type_text(text);
        fixture.key(Key::Enter, Modifiers::NONE);
        fixture.idle(3);
    }
    let quad = row.borrow().state.quad;
    assert!(close(quad[0].distance(quad[1]), 0.0) && close(quad[0].distance(quad[3]), 50.0), "{quad:?}");
}

/// A W that a linked H of 0 flattened stays 0 when H opens with the link off, also when W's start box has no width and
/// its unit became a length.
#[trial]
fn a_width_flattened_through_the_link_stays_when_the_height_opens_alone_in_another_unit() {
    let row = Rc::new(RefCell::new(TransformRow::new(BoxState::from_rect(START), 0.0)));
    // Whether W and H are lengths with the link off, or percentages with it on.
    let lengths = Rc::new(RefCell::new(false));
    let (shown, unit) = (Rc::clone(&row), Rc::clone(&lengths));
    let px = RulerText::new(RulerUnits::pixels(), UnitKind::Pixels);
    let mut fixture = Fixture::new(move |ui| {
        let length = *unit.borrow();
        let mut linked = !length;
        let size = if length { SizeUnit::length(px, px) } else { SizeUnit::default() };
        let start = Rect::new(0.0, 0.0, 0.0, 100.0);
        TransformFields::new("Transform", Bind::bound(&mut *shown.borrow_mut()), start, Bind::bound(&mut linked)).size_unit(size).show(ui);
    });
    fixture.settle();
    for (text, length, height) in [("0", false, 0.0), ("50", true, 50.0)] {
        *lengths.borrow_mut() = length;
        fixture.idle(1);
        let field = fixture.by_label("Height").expect("the fields show Height");
        fixture.click(&field);
        fixture.key(Key::A, Modifiers::COMMAND);
        fixture.type_text(text);
        fixture.key(Key::Enter, Modifiers::NONE);
        fixture.idle(3);
        let quad = row.borrow().state.quad;
        assert!(close(quad[0].distance(quad[1]), 0.0) && close(quad[0].distance(quad[3]), height), "H of {text}: {quad:?}");
    }
}

/// A gesture that opens a collapsed box and is canceled leaves the box collapsed, and the next step still opens it.
#[trial]
fn a_canceled_gesture_on_a_collapsed_box_keeps_the_way_back() {
    let mut h = harness();
    h.fixture.record_paint().settle();
    h.type_into("Width", "0");
    let caption = h.fixture.texts().iter().find(|painted| painted.text == "W").map(|painted| painted.rect.center()).expect("W's caption shows");
    h.fixture.drag_hold_at(caption, egui::vec2(40.0, 0.0)).settle();
    assert!(h.parts().w > 0.0, "the scrub opens the box: {:?}", h.parts());
    craft_ui::runtime::edit::cancel_all(h.fixture.ctx(), CancelReason::Escape);
    h.fixture.frame(Vec::new());
    h.fixture.release_at(caption + egui::vec2(40.0, 0.0)).settle();
    assert_eq!(ends(&h).1, 1, "{:?}", h.host.borrow().events);
    assert!(close(h.number("Width"), 0.0), "{}", h.number("Width"));
    let field = h.target("Width");
    h.fixture.click(&field);
    h.fixture.key(Key::ArrowUp, Modifiers::NONE).idle(3);
    assert!(close(h.number("Width"), 1.0), "{}", h.number("Width"));
}

/// A box too thin to show a width takes no step: up, the range of W ends below the field's rounding, and a step cut to
/// it would scale the linked height to its limit; down, a step to 0 would collapse the box.
#[trial]
fn a_step_on_a_box_too_thin_to_show_leaves_it_alone() {
    let start = Rect::new(0.0, 0.0, 0.00001, 100.0);
    let row = TransformRow::new(BoxState::from_rect(start), 0.0);
    let host = Rc::new(RefCell::new((row, 0_usize)));
    let shown = Rc::clone(&host);
    let mut linked = true;
    let pixels = RulerText::new(RulerUnits::new(1.0, Ticks::decimal(true)), UnitKind::Pixels);
    let mut fixture = Fixture::new(move |ui| {
        let (row, events) = &mut *shown.borrow_mut();
        let fields = TransformFields::new("Transform", Bind::bound(row), start, Bind::bound(&mut linked)).size_unit(SizeUnit::length(pixels, pixels));
        *events += fields.show(ui).events.len();
    });
    fixture.settle();
    let width = fixture.by_label("Width").expect("the fields show Width");
    fixture.click(&width);
    for key in [Key::ArrowUp, Key::ArrowDown] {
        fixture.key(key, Modifiers::NONE).idle(3);
        assert_eq!(*host.borrow(), (row, 0), "{key:?} changes nothing and reports no edit");
    }
}

/// The wheel over a field and a scrub of its caption follow the step rule: X in centimeters goes a tenth as far by
/// 0.1 cm as by the whole centimeter.
#[trial]
fn the_wheel_and_a_caption_scrub_follow_the_length_step() {
    let travel = |rule: Option<fn(UnitKind) -> f64>| {
        let mut h = harness_of(TransformRow::new(BoxState::from_rect(START), 0.0), centimeters_by_millimeters(false, rule));
        h.fixture.record_paint().settle();
        h.type_into("X position", "20");
        let over = h.target("X position").center();
        h.fixture.frame(vec![moved(over)]);
        h.fixture.frame(vec![wheel_lines(1.0)]).idle(3);
        let wheel = h.number("X position") - 20.0;
        let from = h.number("X position");
        let caption = h.fixture.texts().iter().find(|painted| painted.text == "X").map(|painted| painted.rect.center()).expect("X's caption shows");
        h.fixture.drag_at(caption, egui::vec2(40.0, 0.0)).settle();
        (wheel, h.number("X position") - from)
    };
    let (whole_wheel, whole_scrub) = travel(None);
    let (wheel, scrub) = travel(Some(UnitKind::step));
    assert!(wheel > 0.0 && close(wheel * 10.0, whole_wheel), "wheel: {wheel} against {whole_wheel}");
    assert!(scrub > 0.0 && close(scrub * 10.0, whole_scrub), "scrub: {scrub} against {whole_scrub}");
}

/// An interpolation the host makes unavailable lists greyed: its row reads as disabled and a click on it keeps the held
/// choice, while the available rows still pick.
#[trial]
fn an_unavailable_interpolation_lists_disabled_and_cannot_be_picked() {
    use craft_draw::ui::transform::Interpolation;
    use craft_ui::contract::Role;
    use craft_ui::testing::access::name;
    let picked = Rc::new(RefCell::new(Vec::new()));
    let seen = Rc::clone(&picked);
    let mut row = TransformRow::new(BoxState::from_rect(START), 0.0);
    let mut linked = true;
    let mut held = Interpolation::Bilinear;
    let mut fixture = Fixture::new(move |ui| {
        let out = TransformFields::new("Transform", Bind::bound(&mut row), START, Bind::bound(&mut linked))
            .bar()
            .interpolation(Bind::bound(&mut held))
            .unavailable_interpolations(&[Interpolation::Bicubic])
            .show(ui);
        seen.borrow_mut().extend(out.interpolation);
    });
    fixture.room(egui::vec2(1600.0, 80.0)).settle();
    let open = |fixture: &mut Fixture| {
        let select = fixture
            .by_role(Role::COMBO_BOX)
            .into_iter()
            .find(|target| name(fixture.tree(), target.node) == Some("Interpolation"))
            .expect("the bar shows the Interpolation select");
        fixture.click(&select).settle();
    };
    let option = |fixture: &Fixture, label: &str| {
        fixture
            .by_role(Role::LIST_BOX_OPTION)
            .into_iter()
            .find(|target| name(fixture.tree(), target.node) == Some(label))
            .unwrap_or_else(|| panic!("the list shows {label}"))
    };
    open(&mut fixture);
    let bicubic = option(&fixture, "Bicubic");
    assert!(fixture.tree().is_disabled_key(bicubic.node), "Bicubic reads as disabled");
    let nearest = option(&fixture, "Nearest Neighbor");
    assert!(!fixture.tree().is_disabled_key(nearest.node), "Nearest Neighbor stays available");
    fixture.click(&bicubic).settle();
    assert!(picked.borrow().is_empty(), "a click on the greyed row picks nothing");
    if fixture.by_role(Role::LIST_BOX).is_empty() {
        open(&mut fixture);
    }
    let nearest = option(&fixture, "Nearest Neighbor");
    fixture.click(&nearest).settle();
    assert_eq!(picked.borrow().last(), Some(&Interpolation::NearestNeighbor), "an available row still picks");
}

/// A held interpolation the host makes unavailable still reads as the select's value while closed, so assistive
/// technology hears the choice the face shows; only picking it is blocked.
#[trial]
fn an_unavailable_held_interpolation_still_reads_as_the_value() {
    use craft_draw::ui::transform::Interpolation;
    use craft_ui::contract::Role;
    use craft_ui::testing::access::name;
    let mut row = TransformRow::new(BoxState::from_rect(START), 0.0);
    let mut linked = true;
    let mut held = Interpolation::Bicubic;
    let mut fixture = Fixture::new(move |ui| {
        TransformFields::new("Transform", Bind::bound(&mut row), START, Bind::bound(&mut linked))
            .bar()
            .interpolation(Bind::bound(&mut held))
            .unavailable_interpolations(&[Interpolation::Bicubic])
            .show(ui);
    });
    fixture.room(egui::vec2(1600.0, 80.0)).settle();
    let select = fixture
        .by_role(Role::COMBO_BOX)
        .into_iter()
        .find(|target| name(fixture.tree(), target.node) == Some("Interpolation"))
        .expect("the bar shows the Interpolation select");
    assert_eq!(fixture.tree().value_of(select.node), Some("Bicubic"), "the closed select reads the held choice");
}

/// A Free Transform bar over its own session: the session takes the bar's edits, as an app does, and the settings
/// keep what the bar writes.
struct BarHarness {
    fixture: Fixture,
    session: Rc<RefCell<craft_draw::ui::transform::TransformSession<()>>>,
    settings: Rc<RefCell<craft_draw::ui::transform::TransformSettings>>,
}

fn bar_harness() -> BarHarness {
    use craft_draw::ui::transform::{TransformBar, TransformSession, TransformSettings};
    let session = Rc::new(RefCell::new(TransformSession::<()>::new(START)));
    let settings = Rc::new(RefCell::new(TransformSettings::default()));
    let (shown, kept) = (Rc::clone(&session), Rc::clone(&settings));
    let mut fixture = Fixture::new(move |ui| {
        let edits = {
            let session = shown.borrow();
            let mut settings = kept.borrow_mut();
            TransformBar::new("Transform", &session, Bind::bound(&mut *settings)).show(ui).edits
        };
        for edit in edits {
            let _ = shown.borrow_mut().apply(edit, 0.0);
        }
    });
    // Wide enough that the whole strip is in view.
    fixture.window(egui::vec2(2400.0, 900.0)).settle();
    BarHarness { fixture, session, settings }
}

impl BarHarness {
    fn target(&self, label: &str) -> Target {
        self.fixture.by_label(label).unwrap_or_else(|| panic!("the bar shows {label}"))
    }

    fn grid_disabled(&self) -> bool {
        self.fixture.tree().is_disabled_key(self.target("Reference point").node)
    }
}

/// The Show Reference Point check stands immediately before the reference point grid, with X after the grid, and
/// shows no text of its own: nothing else sits between the check and the grid.
#[trial]
fn the_show_reference_point_check_stands_unlabelled_right_before_the_grid() {
    let h = bar_harness();
    let check = h.target("Show Reference Point");
    let grid = h.target("Reference point");
    let x = h.target("X position");
    assert!(check.rect.right() <= grid.rect.left(), "check {:?} before grid {:?}", check.rect, grid.rect);
    assert!(grid.rect.right() <= x.rect.left(), "grid {:?} before X {:?}", grid.rect, x.rect);
    // No label text between the box and the grid: the gap is narrower than the box itself.
    assert!(grid.rect.left() - check.rect.right() < check.rect.width(), "check {:?} grid {:?}", check.rect, grid.rect);
    for other in ["Interpolation", "Angle", "Width"] {
        let rect = h.target(other).rect;
        assert!(rect.right() <= check.rect.left() || rect.left() >= grid.rect.right(), "{other} sits between the check and the grid");
    }
}

/// The grid is disabled, also to accessibility, while the check is off; turning it on enables the grid, shows the
/// reference point and keeps the choice in the settings; turning it off disables the grid again.
#[trial]
fn the_reference_point_grid_takes_input_only_while_the_check_is_on() {
    let mut h = bar_harness();
    assert!(!h.session.borrow().reference_point(), "off by default");
    assert!(h.grid_disabled(), "the grid is disabled while the check is off");
    let check = h.target("Show Reference Point");
    h.fixture.click(&check).settle();
    assert!(h.session.borrow().reference_point() && h.settings.borrow().show_reference_point, "the check turns the point on");
    assert!(!h.grid_disabled(), "the grid is enabled while the check is on");
    let check = h.target("Show Reference Point");
    h.fixture.click(&check).settle();
    assert!(!h.session.borrow().reference_point() && !h.settings.borrow().show_reference_point, "the check turns the point off");
    assert!(h.grid_disabled(), "the grid is disabled again");
}

/// The cells of the reference point grid that are reported as picked.
fn picked_cells(h: &Harness) -> Vec<String> {
    use craft_ui::contract::Role;
    let tree = h.fixture.tree();
    let picked = |target: &Target| tree.selected_of(target.node) == Some(true) || tree.toggled_of(target.node) == Some(Mixed::Same(true));
    let cells = h.fixture.by_role(Role::RADIO_BUTTON);
    assert_eq!(cells.len(), 9, "the grid shows nine cells");
    cells.iter().filter(|cell| picked(cell)).filter_map(|cell| tree.name_of(cell.node).map(str::to_owned)).collect()
}

/// A reference point placed by hand on none of the nine places picks no grid cell and disables the relative-position
/// button, which keeps its state. A click on a cell puts the point there and enables the button again.
#[trial]
fn a_reference_point_placed_by_hand_picks_no_cell_and_disables_the_relative_button() {
    const RELATIVE: &str = "Use relative positioning for reference point";
    let mut config = plain();
    config.bar = true;
    config.relative = true;
    let mut h = harness_of(TransformRow::new(BoxState::from_rect(START), 0.0), config);
    h.fixture.window(egui::vec2(2400.0, 900.0)).settle();
    let disabled = |h: &Harness| h.fixture.tree().is_disabled_key(h.target(RELATIVE).node);
    assert_eq!(picked_cells(&h), ["Center"]);
    assert!(!disabled(&h));

    h.host.borrow_mut().row.state.pivot = Point::new(40.0, 30.0);
    h.fixture.idle(3);
    assert_eq!(picked_cells(&h), [""; 0], "no cell stands for a point placed by hand");
    assert!(disabled(&h));
    // The box is untransformed, so the point's offset is nil while its position is not.
    let offsets = ["X position", "Y position"].map(|label| h.number(label));
    assert!(offsets.iter().all(|offset| offset.abs() < 1e-6), "X and Y stay relative: {offsets:?}");
    let button = h.target(RELATIVE);
    h.fixture.click(&button).settle();
    assert!(h.host.borrow().relative, "a click on the disabled button changes nothing");

    let centre = h.target("Center");
    h.fixture.click(&centre).settle();
    assert_eq!(h.row().state.pivot, START.center(), "a pick from no cell moves the point");
    assert_eq!(picked_cells(&h), ["Center"]);
    assert!(!disabled(&h));
}

/// The bar's Interpolation select shows each of the six methods by its name.
#[trial]
fn the_interpolation_select_names_each_of_the_six_methods() {
    use craft_draw::ui::transform::Interpolation;
    let names = ["Nearest Neighbor", "Bilinear", "Bicubic", "Bicubic Smoother", "Bicubic Sharper", "Bicubic Automatic"];
    for (choice, name) in Interpolation::ALL.into_iter().zip(names) {
        let mut row = TransformRow::new(BoxState::from_rect(START), 0.0);
        let (mut linked, mut held) = (true, choice);
        let mut fixture = Fixture::new(move |ui| {
            TransformFields::new("Transform", Bind::bound(&mut row), START, Bind::bound(&mut linked))
                .bar()
                .interpolation(Bind::bound(&mut held))
                .show(ui);
        });
        fixture.settle();
        let texts: Vec<String> = fixture.texts().iter().map(|run| run.text.clone()).collect();
        assert_eq!(texts.last().map(String::as_str), Some(name), "{choice:?}: {texts:?}");
    }
}

#[trial]
fn the_menu_lists_the_six_methods_in_order_and_each_id_reads_back() {
    use craft_draw::ui::transform::Interpolation;
    let ids: Vec<&str> = Interpolation::ALL.iter().map(|choice| choice.id()).collect();
    assert_eq!(ids, ["nearest", "bilinear", "bicubic", "bicubicSmoother", "bicubicSharper", "bicubicAutomatic"]);
    for choice in Interpolation::ALL {
        assert_eq!(Interpolation::from_id(choice.id()), Some(choice));
    }
    for unknown in ["", "Bicubic", "lanczos", "preserveDetails"] {
        assert_eq!(Interpolation::from_id(unknown), None, "{unknown:?}");
    }
    assert_eq!(Interpolation::default(), Interpolation::Bicubic);
}

#[trial]
fn saved_choices_keep_their_names() {
    use craft_draw::ui::transform::Interpolation;
    // The persisted settings store the serde name: the three earlier ones are unchanged.
    for (choice, name) in [
        (Interpolation::Bicubic, "\"bicubic\""),
        (Interpolation::Bilinear, "\"bilinear\""),
        (Interpolation::NearestNeighbor, "\"nearestNeighbor\""),
        (Interpolation::BicubicSmoother, "\"bicubicSmoother\""),
        (Interpolation::BicubicSharper, "\"bicubicSharper\""),
        (Interpolation::BicubicAutomatic, "\"bicubicAutomatic\""),
    ] {
        assert_eq!(serde_json::to_string(&choice).ok().as_deref(), Some(name));
        assert_eq!(serde_json::from_str::<Interpolation>(name).ok(), Some(choice));
    }
}

/// What a host of the length fields' own units menus keeps: each field's unit in the order X, Y, W, H, the box, and
/// whether the menus are offered.
struct UnitHost {
    row: TransformRow,
    linked: bool,
    units: [UnitKind; 4],
    offered: bool,
    picks: Vec<(TransformField, UnitKind)>,
}

const LENGTH_FIELDS: [(TransformField, &str); 4] =
    [(TransformField::X, "X position"), (TransformField::Y, "Y position"), (TransformField::W, "Width"), (TransformField::H, "Height")];

/// The panel form in a document of 300 px/in whose four length fields start in pixels and each keep the unit picked.
fn unit_fields() -> (Fixture, Rc<RefCell<UnitHost>>) {
    let row = TransformRow::new(BoxState::from_rect(START), 0.0);
    let host = Rc::new(RefCell::new(UnitHost { row, linked: false, units: [UnitKind::Pixels; 4], offered: true, picks: Vec::new() }));
    let seen = Rc::clone(&host);
    let mut fixture = Fixture::new(move |ui| {
        let UnitHost { row, linked, units, offered, picks } = &mut *seen.borrow_mut();
        let entries = [Entry::new(UnitKind::Pixels, "Pixels"), Entry::new(UnitKind::Inches, "Inches")];
        let text = |kind: UnitKind| {
            let per_doc = if kind == UnitKind::Inches { 1.0 / 300.0 } else { 1.0 };
            RulerText::new(RulerUnits::new(per_doc, Ticks::decimal(false)), kind)
        };
        let [x, y, w, h] = units.map(text);
        let out = TransformFields::new("Transform", Bind::bound(row), START, Bind::bound(linked))
            .rulers(CanvasRulers::new(x, y, Point::ZERO))
            .size_unit(SizeUnit::length(w, h))
            .length_units(if *offered { &entries } else { &[] })
            .pixels_per_inch(300.0)
            .show(ui);
        if let Some((field, unit)) = out.length_unit_picked {
            picks.push((field, unit));
            if let Some(at) = LENGTH_FIELDS.iter().position(|(length, _)| *length == field) {
                units[at] = unit;
            }
        }
    });
    fixture.settle();
    (fixture, host)
}

fn right_click(fixture: &mut Fixture, label: &str) {
    let at = fixture.by_label(label).unwrap_or_else(|| panic!("the fields show {label}")).center();
    fixture.frame(vec![pointer::moved(at)]);
    fixture.frame(vec![pointer::secondary(at, true)]);
    fixture.frame(vec![pointer::secondary(at, false)]);
    fixture.settle();
}

/// The rows of any open menu.
fn open_rows(fixture: &Fixture) -> usize {
    [Role::MENU_ITEM, Role::MENU_ITEM_CHECK_BOX, Role::MENU_ITEM_RADIO].into_iter().map(|role| fixture.by_role(role).len()).sum()
}

/// Each of X, Y, W and H opens its own units menu and reports the pick for itself alone; the box stays as it is.
#[trial]
fn each_length_field_picks_its_own_unit() {
    let (mut fixture, host) = unit_fields();
    let start = host.borrow().row;
    for (at, (field, label)) in LENGTH_FIELDS.into_iter().enumerate() {
        right_click(&mut fixture, label);
        assert_eq!(open_rows(&fixture), 2, "{label} opens the units menu and no edit menu");
        let inches = fixture.by_label("Inches").unwrap_or_else(|| panic!("{label}'s menu lists Inches"));
        fixture.click(&inches);
        fixture.settle();
        let host = host.borrow();
        assert_eq!(host.picks.last(), Some(&(field, UnitKind::Inches)), "{label}");
        assert_eq!(host.picks.len(), at + 1, "one pick for {label}");
        assert_eq!(host.row, start, "a pick changes no geometry");
    }
}

/// With an empty list a right click opens nothing, the edit menu included.
#[trial]
fn an_empty_units_list_opens_no_menu() {
    let (mut fixture, host) = unit_fields();
    host.borrow_mut().offered = false;
    fixture.settle();
    for (_, label) in LENGTH_FIELDS {
        right_click(&mut fixture, label);
        assert_eq!(open_rows(&fixture), 0, "{label} opens no menu");
    }
}

/// A length typed in another unit converts through the document's resolution, whichever units the fields show.
#[trial]
fn typed_lengths_convert_at_the_documents_resolution_in_mixed_units() {
    let (mut fixture, host) = unit_fields();
    host.borrow_mut().units[2] = UnitKind::Inches;
    fixture.settle();
    for (label, text, side) in [("Width", "150 px", 1), ("Height", "1 in", 3)] {
        let field = fixture.by_label(label).unwrap_or_else(|| panic!("the fields show {label}"));
        fixture.click(&field);
        fixture.key(Key::A, Modifiers::COMMAND);
        fixture.type_text(text);
        fixture.key(Key::Enter, Modifiers::NONE);
        fixture.settle();
        let quad = host.borrow().row.state.quad;
        let expected = if side == 1 { 150.0 } else { 300.0 };
        assert!((quad[0].distance(quad[side]) - expected).abs() < 1e-6, "{label} {text}: {quad:?}");
    }
}
