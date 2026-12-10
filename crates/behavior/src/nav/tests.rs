//! Tests for flat and spatial navigation.

use super::*;
use crate::intent::{MoveMods, NavMove};
use emath::Rect;

struct Rows {
    depth: Vec<usize>,
    open: Vec<bool>,
    children: Vec<bool>,
    disabled: Vec<usize>,
}

impl Rows {
    fn flat(n: usize) -> Rows {
        Rows { depth: vec![0; n], open: vec![false; n], children: vec![false; n], disabled: vec![] }
    }
}

impl NavOutline for Rows {
    fn len(&self) -> usize {
        self.depth.len()
    }
    fn depth(&self, at: usize) -> usize {
        self.depth[at]
    }
    fn has_children(&self, at: usize) -> bool {
        self.children[at]
    }
    fn open(&self, at: usize) -> bool {
        self.open[at]
    }
    fn is_section(&self, _: usize) -> bool {
        false
    }
    fn enabled(&self, at: usize) -> bool {
        !self.disabled.contains(&at)
    }
}

fn go(shape: NavShape, rows: &Rows, state: &mut NavState, mv: NavMove) -> NavStep {
    step(shape, rows, state, mv, MoveMods::PLAIN)
}

#[test]
fn flat_moves_skip_disabled_rows_and_stop_or_wrap_at_the_ends() {
    let mut rows = Rows::flat(5);
    rows.disabled = vec![2];
    let mut state = NavState::at(1);
    assert_eq!(go(NavShape::Flat, &rows, &mut state, NavMove::Down), NavStep::Moved(3));
    assert_eq!(go(NavShape::Flat, &rows, &mut state, NavMove::End), NavStep::Moved(4));
    assert_eq!(go(NavShape::Flat, &rows, &mut state, NavMove::Forward), NavStep::Stay);
    state.wrap = true;
    assert_eq!(go(NavShape::Flat, &rows, &mut state, NavMove::Forward), NavStep::Moved(0));
    assert_eq!(go(NavShape::Flat, &rows, &mut state, NavMove::PageDown), NavStep::Moved(4));
    let mut none = NavState::new();
    assert_eq!(go(NavShape::Flat, &rows, &mut none, NavMove::Up), NavStep::Moved(4), "the first backward move lands on the last row");
}

/// Rows of 3, 1 and 2 positions; a sheet of 3 rows by 4 columns; four items at free positions.
struct Shapes;

impl NavOutline for Shapes {
    fn len(&self) -> usize {
        6
    }
    fn depth(&self, _: usize) -> usize {
        0
    }
    fn has_children(&self, _: usize) -> bool {
        false
    }
    fn open(&self, _: usize) -> bool {
        false
    }
    fn is_section(&self, _: usize) -> bool {
        false
    }
    fn enabled(&self, _: usize) -> bool {
        true
    }
    fn row_len(&self, row: usize) -> Option<usize> {
        [3, 1, 2].get(row).copied()
    }
    fn columns(&self) -> usize {
        4
    }
    fn rect(&self, at: usize) -> Option<Rect> {
        let spots = [(0.0, 0.0), (100.0, 10.0), (10.0, 100.0), (110.0, 110.0), (200.0, 0.0), (0.0, 200.0)];
        spots.get(at).map(|&(x, y)| Rect::from_min_size(emath::Pos2::new(x, y), emath::Vec2::splat(20.0)))
    }
}

#[test]
fn spatial_moves_go_to_the_nearest_item_in_that_direction() {
    let mut state = NavState::at(0);
    let go = |state: &mut NavState, mv| step(NavShape::Spatial, &Shapes, state, mv, MoveMods::PLAIN);
    assert_eq!(go(&mut state, NavMove::Forward), NavStep::Moved(1), "the near item at the right, not the far one in line");
    assert_eq!(go(&mut state, NavMove::Down), NavStep::Moved(3));
    assert_eq!(go(&mut state, NavMove::Back), NavStep::Moved(2));
    assert_eq!(go(&mut state, NavMove::Up), NavStep::Moved(0));
    assert_eq!(go(&mut state, NavMove::Up), NavStep::Stay);
}

/// Two rows of two items of uneven width, the second row's first item a little wider: a radio group laid out in rows.
struct UnevenRows;

impl NavOutline for UnevenRows {
    fn len(&self) -> usize {
        4
    }
    fn depth(&self, _: usize) -> usize {
        0
    }
    fn has_children(&self, _: usize) -> bool {
        false
    }
    fn open(&self, _: usize) -> bool {
        false
    }
    fn is_section(&self, _: usize) -> bool {
        false
    }
    fn enabled(&self, _: usize) -> bool {
        true
    }
    fn rect(&self, at: usize) -> Option<Rect> {
        let spots = [(0.0, 0.0, 67.5), (71.5, 0.0, 70.0), (0.0, 28.0, 70.1), (74.1, 28.0, 70.4)];
        spots.get(at).map(|&(x, y, width)| Rect::from_min_size(emath::Pos2::new(x, y), emath::Vec2::new(width, 24.0)))
    }
}

#[test]
fn spatial_moves_keep_to_the_row_or_column_they_start_in() {
    let mut state = NavState::at(0);
    let go = |state: &mut NavState, mv| step(NavShape::Spatial, &UnevenRows, state, mv, MoveMods::PLAIN);
    assert_eq!(go(&mut state, NavMove::Forward), NavStep::Moved(1), "Right goes along the row, not to the wider item below");
    assert_eq!(go(&mut state, NavMove::Down), NavStep::Moved(3));
    assert_eq!(go(&mut state, NavMove::Back), NavStep::Moved(2));
    assert_eq!(go(&mut state, NavMove::Up), NavStep::Moved(0));
}

#[test]
fn snap_to_step_keeps_stops_and_range_ends() {
    assert_eq!(snap_to_step(9.5, 4.0, 0.0, 0.0..=10.0), 10.0, "the end of the range is a stop");
    assert_eq!(snap_to_step(9.0, 4.0, 0.0, 0.0..=10.0), 10.0, "a tie goes to the larger stop");
    assert_eq!(snap_to_step(-2.5, 1.0, 0.0, f64::NEG_INFINITY..=f64::INFINITY), -2.0, "ties go up for negatives too");
    assert_eq!(snap_to_step(0.3, 0.1, 0.0, 0.0..=1.0), 0.3, "a value on a stop comes back unchanged");
    assert_eq!(snap_to_step(4.9, 2.0, 0.0, 1.0..=10.0), 4.0, "the grid starts at the origin, not the range");
    assert_eq!(snap_to_step(12.0, 0.0, 0.0, 0.0..=10.0), 10.0, "a step of 0 only clamps");
}

/// A wheel share of `notches` lines up with `mods`, as the service hands a value control a mouse wheel's.
fn notched(notches: f32, mods: craft_keymap::Mods) -> crate::wheel::Wheel {
    let mut wheel =
        crate::wheel::Wheel::new(emath::Vec2::new(0.0, notches * 40.0), mods, crate::wheel::WheelUnit::Line, crate::wheel::WheelPhase::Move);
    wheel.lines = emath::Vec2::new(0.0, notches);
    wheel
}

/// photocraft#19749: in an options bar only whole notches step, Alt and Ctrl/Cmd step like a plain notch on a whole-step
/// field (Opacity) and not at all on a fractional one (Feather), and Shift, with Ctrl/Cmd too, steps ten; elsewhere
/// the wheel keeps its rule.
#[test]
fn the_bar_wheel_rule_counts_whole_notches_and_reads_alt_and_ctrl_by_the_field_s_step() {
    use craft_keymap::Mods;
    let opacity = ValueSteps::new(50.0, 0.0, 100.0, 1.0, 10.0);
    let feather = ValueSteps::new(0.5, 0.0, 1000.0, 0.1, 1.0);
    // A fractional step above one is still fractional.
    let spacing = ValueSteps::new(3.0, 0.0, 1000.0, 1.5, 15.0);
    let alt = Mods { alt: true, ..Mods::NONE };
    let cmd = Mods { cmd: true, ..Mods::NONE };
    let ctrl = Mods { ctrl: true, ..Mods::NONE };
    let shift = Mods { shift: true, ..Mods::NONE };
    let cmd_shift = Mods { cmd: true, shift: true, ..Mods::NONE };
    let bar = |steps: &ValueSteps, notches: f32, mods: Mods| wheel_step_by(steps, ValueAxes::Both, &notched(notches, mods), false, WheelRule::Bar);
    let set = |result: StepResult| match result {
        StepResult::Set(value) => Some(value),
        _ => None,
    };
    let plain = set(bar(&opacity, 1.0, Mods::NONE)).expect("a plain notch steps");
    for mods in [alt, cmd, ctrl] {
        assert_eq!(set(bar(&opacity, 1.0, mods)), Some(plain), "{mods:?} on a whole-step field steps like a plain notch");
        assert_eq!(set(bar(&feather, 1.0, mods)), None, "{mods:?} on a fractional-step field steps nothing");
        assert_eq!(set(bar(&spacing, 1.0, mods)), None, "{mods:?} on a step of 1.5 steps nothing");
    }
    let ten = set(bar(&opacity, 1.0, shift)).expect("Shift steps");
    assert!(ten > plain, "Shift steps further than a plain notch");
    assert_eq!(set(bar(&opacity, 1.0, cmd_shift)), Some(ten), "Ctrl/Cmd with Shift steps as Shift does");
    let shift_alt = Mods { shift: true, alt: true, ..Mods::NONE };
    assert_eq!(set(bar(&opacity, 1.0, shift_alt)), Some(plain), "Shift with Alt keeps the notch on a whole-step field");
    assert_eq!(set(bar(&feather, 1.0, shift_alt)), Some(0.6), "Shift with Alt keeps the notch on a fractional-step field too");
    assert!(set(bar(&feather, 1.0, shift)).is_some_and(|v| v > 0.5), "Shift still steps a fractional-step field");
    assert_eq!(set(bar(&opacity, 0.34, Mods::NONE)), None, "part of a notch steps nothing");
    let two = set(bar(&opacity, 2.0, Mods::NONE)).expect("two notches step");
    assert!(two > plain, "two notches step further than one");
    // Outside an options bar the wheel keeps its rule: Alt steps fine and a part notch still counts one.
    let scaled = |notches: f32, mods: Mods| set(wheel_step(&opacity, ValueAxes::Both, &notched(notches, mods), false));
    assert!(scaled(1.0, alt).is_some_and(|v| v > 50.0 && v < plain), "Alt steps fine outside a bar");
    assert_eq!(scaled(0.34, Mods::NONE), Some(plain), "a part notch counts one outside a bar");
}
