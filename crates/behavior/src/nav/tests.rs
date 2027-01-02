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

/// A lead past the last position, on an entry a row cap cut off, comes back with a move: End reports the last position
/// as a move, and only the next End stays.
#[test]
fn a_lead_past_the_last_position_moves_back_among_them() {
    let rows = Rows::flat(5);
    let mut state = NavState::at(9);
    assert_eq!(go(NavShape::Flat, &rows, &mut state, NavMove::End), NavStep::Moved(4));
    assert_eq!(go(NavShape::Flat, &rows, &mut state, NavMove::End), NavStep::Stay);
    let mut state = NavState::at(9);
    assert_eq!(go(NavShape::Flat, &rows, &mut state, NavMove::Back), NavStep::Moved(3));
}

/// Seven rows flowing down columns of three: Left and Right keep the row across columns and stop where the next column
/// is too short; Down at a column's foot goes on to the top of the next one.
#[test]
fn column_flow_moves_across_by_a_column_and_down_through_the_order() {
    let rows = Rows::flat(7);
    let shape = NavShape::column_flow(3);
    let mut state = NavState::at(1);
    assert_eq!(go(shape, &rows, &mut state, NavMove::Forward), NavStep::Moved(4), "Right keeps the row in the next column");
    assert_eq!(go(shape, &rows, &mut state, NavMove::Forward), NavStep::Stay, "the last column has no second row");
    assert_eq!(go(shape, &rows, &mut state, NavMove::Back), NavStep::Moved(1));
    assert_eq!(go(shape, &rows, &mut state, NavMove::Back), NavStep::Stay, "the first column has none before it");
    let mut foot = NavState::at(2);
    assert_eq!(go(shape, &rows, &mut foot, NavMove::Down), NavStep::Moved(3), "a column's foot leads to the next column's top");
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

/// Items at the places given; `None` for one that is not laid out. One with no width stands for a disabled item.
struct Placed(Vec<Option<Rect>>);

impl NavOutline for Placed {
    fn len(&self) -> usize {
        self.0.len()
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
    fn enabled(&self, at: usize) -> bool {
        self.rect(at).is_none_or(|rect| rect.width() > 0.0)
    }
    fn rect(&self, at: usize) -> Option<Rect> {
        self.0.get(at).copied().flatten()
    }
}

/// An item `width` wide and 20 high at `x` and `y`.
fn placed(x: f32, y: f32, width: f32) -> Option<Rect> {
    Some(Rect::from_min_size(emath::pos2(x, y), emath::vec2(width, 20.0)))
}

/// Two columns of buttons (0 1, 2 3 and 4 alone) over two controls as wide as both columns (5, 6) and a row of three
/// (7 8 9): Up and Down go a row at a time and Left and Right step through the order over the row ends.
#[test]
fn placed_rows_go_up_and_down_by_position_and_sideways_through_the_order() {
    let rows = Placed(vec![
        placed(0.0, 0.0, 20.0),
        placed(24.0, 0.0, 20.0),
        placed(0.0, 24.0, 20.0),
        placed(24.0, 24.0, 20.0),
        placed(0.0, 48.0, 20.0),
        placed(0.0, 80.0, 44.0),
        placed(0.0, 104.0, 44.0),
        placed(0.0, 128.0, 12.0),
        placed(16.0, 128.0, 12.0),
        placed(32.0, 128.0, 12.0),
    ]);
    let walk = |from: usize, mv: NavMove| {
        let mut state = NavState::at(from);
        std::iter::from_fn(|| match step(NavShape::PlacedRows, &rows, &mut state, mv, MoveMods::PLAIN) {
            NavStep::Moved(to) => Some(to),
            _ => None,
        })
        .collect::<Vec<_>>()
    };
    assert_eq!(walk(0, NavMove::Down), [2, 4, 5, 6, 8], "Down visits each wide control and the middle of the last row");
    assert_eq!(walk(1, NavMove::Down), [3, 4, 5, 6, 8], "from the second column Down reaches the shorter row too");
    assert_eq!(walk(9, NavMove::Up), [6, 5, 4, 2, 0]);
    assert_eq!(walk(4, NavMove::Forward), [5, 6, 7, 8, 9], "Right goes on past the ends of the rows");
    assert_eq!(walk(5, NavMove::Back), [4, 3, 2, 1, 0]);

    let mut state = NavState::at(1).page(3);
    let page = |state: &mut NavState, mv| step(NavShape::PlacedRows, &rows, state, mv, MoveMods::PLAIN);
    assert_eq!(page(&mut state, NavMove::PageDown), NavStep::Moved(5), "a page goes as many rows as it covers");
    assert_eq!(page(&mut state, NavMove::PageDown), NavStep::Moved(8), "and stops at the last row");
    assert_eq!(page(&mut state, NavMove::Start), NavStep::Moved(0));
}

/// The row under a tall control beside two short ones, and an item under both columns: the lower short one is no row
/// below the tall one it stands beside, and of the items below, one under the lead comes before one whose middle is
/// nearer but which stands beside it.
#[test]
fn placed_rows_keep_what_stands_beside_a_tall_item_out_of_the_row_below_it() {
    let tall = Some(Rect::from_min_size(emath::pos2(0.0, 0.0), emath::vec2(20.0, 44.0)));
    let rows = Placed(vec![tall, placed(24.0, 0.0, 20.0), placed(24.0, 24.0, 20.0), placed(-200.0, 48.0, 205.0), placed(21.0, 48.0, 20.0)]);
    let down = |from| step(NavShape::PlacedRows, &rows, &mut NavState::at(from), NavMove::Down, MoveMods::PLAIN);
    assert_eq!(down(0), NavStep::Moved(3), "the item under the tall one, though the middle of the next is nearer");
    assert_eq!(down(1), NavStep::Moved(2), "the short ones are rows of their own, and the tall one is not below the first");
}

/// Three items stacked beside a tall one, between an item above them and one below: from either side the move goes to the
/// nearest of the stack, not past it to another that also stands beside the tall item, though one of them is nearer to
/// the middle of the lead.
#[test]
fn placed_rows_enter_a_stack_beside_a_tall_item_at_its_near_end() {
    let tall = Some(Rect::from_min_size(emath::pos2(0.0, 24.0), emath::vec2(20.0, 100.0)));
    let rows = Placed(vec![
        placed(24.0, 0.0, 20.0),
        tall,
        placed(24.0, 24.0, 40.0),
        placed(24.0, 56.0, 20.0),
        placed(24.0, 104.0, 40.0),
        placed(24.0, 128.0, 20.0),
    ]);
    let go = |from, mv| step(NavShape::PlacedRows, &rows, &mut NavState::at(from), mv, MoveMods::PLAIN);
    assert_eq!(go(0, NavMove::Down), NavStep::Moved(2), "the top of the stack");
    assert_eq!(go(5, NavMove::Up), NavStep::Moved(4), "the bottom of the stack");
}

/// From an item under the middle of two others, as wide as both or narrower than the gap between them, Up goes to the
/// first of them, also where a fractional scale puts the second a little nearer.
#[test]
fn placed_rows_take_the_first_of_two_items_about_as_near() {
    for shift in [-0.3, 0.0, 0.3] {
        let up = |over: [Option<Rect>; 2], from| {
            let rows = Placed(vec![over[0], over[1], from]);
            step(NavShape::PlacedRows, &rows, &mut NavState::at(2), NavMove::Up, MoveMods::PLAIN)
        };
        let wide = up([placed(0.0, 0.0, 30.0), placed(33.0, 0.0, 30.0)], placed(shift, 24.0, 63.0));
        assert_eq!(wide, NavStep::Moved(0), "shifted by {shift}");
        let narrow = up([placed(0.0, 0.0, 20.0), placed(60.0, 0.0, 20.0)], placed(30.0 + shift, 24.0, 20.0));
        assert_eq!(narrow, NavStep::Moved(0), "in the gap, shifted by {shift}");
    }
}

/// A short item that stands low beside a tall one, at its foot, is in the row of the tall one: Down goes to it from the
/// item over it, and from it to the row below both.
#[test]
fn placed_rows_reach_a_short_item_at_the_foot_of_a_tall_one() {
    let tall = Some(Rect::from_min_size(emath::pos2(0.0, 24.0), emath::vec2(20.0, 64.0)));
    let rows = Placed(vec![placed(0.0, 0.0, 20.0), placed(24.0, 0.0, 20.0), tall, placed(24.0, 68.0, 20.0), placed(0.0, 92.0, 44.0)]);
    let down = |from| step(NavShape::PlacedRows, &rows, &mut NavState::at(from), NavMove::Down, MoveMods::PLAIN);
    assert_eq!(down(0), NavStep::Moved(2));
    assert_eq!(down(1), NavStep::Moved(3), "the item under the lead, not the tall one beside it");
    assert_eq!(down(3), NavStep::Moved(4));
}

/// An item out of view that did not run has no place: it counts as below the placed items before it in the order. Down
/// reaches it before a lower placed item that comes after it, and where no placed item is left, and Up reaches it before
/// the items over it.
#[test]
fn placed_rows_reach_an_item_with_no_place_through_the_order() {
    let rows = Placed(vec![placed(0.0, 0.0, 20.0), placed(24.0, 0.0, 20.0), None, placed(0.0, 48.0, 44.0), None, None]);
    let go = |from, mv| step(NavShape::PlacedRows, &rows, &mut NavState::at(from), mv, MoveMods::PLAIN);
    assert_eq!(go(0, NavMove::Down), NavStep::Moved(2), "not past it to the placed item below");
    assert_eq!(go(2, NavMove::Down), NavStep::Moved(3));
    assert_eq!(go(3, NavMove::Down), NavStep::Moved(4), "with nothing placed below");
    assert_eq!(go(5, NavMove::Down), NavStep::Stay);
    assert_eq!(go(5, NavMove::Up), NavStep::Moved(4));
    assert_eq!(go(3, NavMove::Up), NavStep::Moved(2), "not past it to the placed items above");
    assert_eq!(go(1, NavMove::Up), NavStep::Stay, "nothing is above the first row");
    let end = Placed(vec![placed(0.0, 0.0, 20.0), placed(24.0, 0.0, 20.0), None]);
    let down = step(NavShape::PlacedRows, &end, &mut NavState::at(0), NavMove::Down, MoveMods::PLAIN);
    assert_eq!(down, NavStep::Moved(2), "from the start of the last row too, past the item beside it");
    let past_disabled = Placed(vec![placed(0.0, 0.0, 20.0), placed(24.0, 96.0, 0.0), None, placed(0.0, 48.0, 20.0)]);
    let down = step(NavShape::PlacedRows, &past_disabled, &mut NavState::at(2), NavMove::Down, MoveMods::PLAIN);
    assert_eq!(down, NavStep::Moved(3), "a disabled item before it does not put it lower");
}

/// Two columns side by side whose order runs down the first and then the second. Up from an item with no place at the
/// foot of the first column goes to the item over it, though the second column's items come after it and stand higher.
#[test]
fn placed_rows_leave_an_item_with_no_place_at_the_foot_of_a_column() {
    let rows = Placed(vec![placed(0.0, 0.0, 20.0), placed(0.0, 24.0, 20.0), None, placed(24.0, 0.0, 20.0), placed(24.0, 24.0, 20.0)]);
    let go = |from, mv| step(NavShape::PlacedRows, &rows, &mut NavState::at(from), mv, MoveMods::PLAIN);
    assert_eq!(go(1, NavMove::Down), NavStep::Moved(2));
    assert_eq!(go(2, NavMove::Up), NavStep::Moved(1));
    assert_eq!(go(2, NavMove::Down), NavStep::Stay, "the next column is not below it");
    let short = Placed(vec![placed(0.0, 0.0, 20.0), None, placed(24.0, 0.0, 20.0), placed(24.0, 24.0, 20.0)]);
    let up = step(NavShape::PlacedRows, &short, &mut NavState::at(3), NavMove::Up, MoveMods::PLAIN);
    assert_eq!(up, NavStep::Moved(2), "the item over the lead, not the one with no place in the other column");
}

/// Where the order goes down one column and then up to the head of another, and the item at the foot of the first has no
/// place, a run of Down or of Up comes to an end: it never returns to an item it left. An item below both columns is
/// still reached, and so is the one with no place.
#[test]
fn placed_rows_never_cycle_through_an_item_with_no_place() {
    let columns = [placed(0.0, 0.0, 20.0), placed(0.0, 24.0, 20.0), None, placed(24.0, 0.0, 20.0)];
    let walk = |items: &[Option<Rect>], from: usize, mv: NavMove| {
        let rows = Placed(items.to_vec());
        let mut state = NavState::at(from);
        // A run that ends visits each item at most once.
        let moves = std::iter::from_fn(|| match step(NavShape::PlacedRows, &rows, &mut state, mv, MoveMods::PLAIN) {
            NavStep::Moved(to) => Some(to),
            _ => None,
        });
        moves.take(items.len() + 1).collect::<Vec<_>>()
    };
    assert_eq!(walk(&columns, 0, NavMove::Down), [1, 2]);
    assert_eq!(walk(&columns, 3, NavMove::Down), [1, 2], "the only lower item is in the first column");

    let over_a_footer = [&columns[..], &[placed(0.0, 72.0, 44.0)]].concat();
    assert_eq!(walk(&over_a_footer, 0, NavMove::Down), [1, 2, 4], "past the head of the second column, which is higher");
    assert_eq!(walk(&over_a_footer, 3, NavMove::Down), [1, 2, 4]);
    assert_eq!(walk(&over_a_footer, 4, NavMove::Up), [2, 1, 0]);

    let raised = [placed(0.0, 48.0, 20.0), None, placed(24.0, 24.0, 20.0)];
    assert_eq!(walk(&raised, 0, NavMove::Up), [2], "not down to the item that comes after the lowest one");
    assert_eq!(walk(&raised, 2, NavMove::Down), [0, 1]);
    let over_another = [&raised[..], &[None]].concat();
    assert_eq!(walk(&over_another, 0, NavMove::Down), [1, 3], "past the higher item to the next one with no place");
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

/// `WheelCarry` adds part notches until they make a whole one, counts a point share's scroll in notches of the
/// control, hands a share of several notches on whole, and drops its part on a turn the other way and at a gesture's
/// end.
#[test]
fn wheel_carry_adds_part_notches_into_whole_ones() {
    use crate::wheel::{Wheel, WheelPhase, WheelUnit};
    use craft_keymap::Mods;
    use emath::Vec2;
    let steps = ValueSteps::new(50.0, 0.0, 100.0, 1.0, 10.0);
    let notch = Vec2::splat(40.0);
    let points = |y: f32| Wheel::new(Vec2::new(0.0, y), Mods::NONE, WheelUnit::Point, WheelPhase::Move);
    let mut carry = WheelCarry::default();
    let mut step = |wheel: Wheel| wheel_step(&steps, ValueAxes::Both, &carry.carry(wheel, notch), false);
    let quarters: Vec<_> = (0..4).map(|_| step(notched(0.25, Mods::NONE))).collect();
    let (ignored, one_up) = (StepResult::Ignored, StepResult::Set(51.0));
    assert_eq!(quarters, [ignored, ignored, ignored, one_up], "four quarter lines step one notch");
    let thirds: Vec<_> = (0..3).map(|_| step(notched(0.333, Mods::NONE))).collect();
    assert_eq!(thirds, [ignored, ignored, one_up], "three thirds rounded to a thousandth step one notch");
    assert_eq!(step(points(80.0)), StepResult::Set(52.0), "a point share of two notches steps two");
    assert_eq!(step(points(20.0)), ignored, "half a notch of points steps nothing");
    assert_eq!(step(points(20.0)), one_up, "the other half completes the notch");
    for _ in 0..49 {
        assert_eq!(step(points(0.8)), ignored);
    }
    assert_eq!(step(points(0.8)), one_up, "the fiftieth point share completes one notch");
    assert_eq!(step(notched(0.75, Mods::NONE)), ignored);
    assert_eq!(step(notched(-0.5, Mods::NONE)), ignored, "a turn the other way drops the part up");
    assert_eq!(step(notched(-0.5, Mods::NONE)), StepResult::Set(49.0), "and counts from where it turned");
    assert_eq!(step(notched(0.75, Mods::NONE)), ignored);
    let mut end = points(0.0);
    end.phase = WheelPhase::End;
    assert_eq!(step(end), ignored, "a gesture's end steps nothing");
    assert_eq!(step(notched(0.25, Mods::NONE)), ignored, "and the next gesture starts from no part");
    assert_eq!(step(notched(0.75, Mods::NONE)), one_up);
    assert_eq!(step(notched(1.999, Mods::NONE)), StepResult::Set(52.0), "1.999 lines round up to two notches");
    assert_eq!(step(notched(-0.998, Mods::NONE)), ignored, "the remainder from rounding does not add to a reverse turn");
    let mut nan = notched(0.5, Mods::NONE);
    nan.lines = Vec2::new(0.0, f32::NAN);
    assert_eq!(step(nan), ignored, "lines that are not a number step nothing");
    assert_eq!(step(notched(0.5, Mods::NONE)), ignored, "and drop the part");
    assert!(!carry.is_empty(), "half a notch is kept");
    let mut infinite = notched(0.5, Mods::NONE);
    infinite.scroll.y = f32::INFINITY;
    assert_eq!(carry.carry(infinite, notch), infinite, "infinite scroll is returned unchanged");
    assert!(carry.is_empty(), "infinite scroll drops the part");
    carry.carry(points(20.0), notch);
    assert!(!carry.is_empty(), "half a notch is kept");
    let mut nan = points(0.0);
    nan.lines = Vec2::new(f32::NAN, 0.0);
    carry.carry(nan, notch);
    assert!(carry.is_empty(), "NaN lines with zero scroll drop the part");
    carry.carry(points(0.02), notch);
    assert!(!carry.is_empty(), "a tiny point share is kept");
}

/// `wheel_notches` reads a share as its direction, its whole notches and the modifiers' scale, and a scroll that is not
/// a number as no notches; `wheel_step_by` steps by their product.
#[test]
fn wheel_notches_count_whole_lines_in_the_scroll_s_direction() {
    use craft_keymap::Mods;
    let steps = ValueSteps::new(50.0, 0.0, 100.0, 1.0, 10.0);
    let notches = |lines: f32, mods: Mods| wheel_notches(&steps, ValueAxes::Both, &notched(lines, mods), false, WheelRule::Scaled);
    let two_down = notches(-2.0, Mods::NONE).expect("two lines down are notches");
    assert_eq!((two_down.direction, two_down.count, two_down.scale), (-1, 2.0, 1.0));
    let shift = notches(1.0, Mods { shift: true, ..Mods::NONE }).expect("a Shift line is a notch");
    assert_eq!((shift.direction, shift.count, shift.scale), (1, 1.0, 10.0));
    assert_eq!(wheel_step_by(&steps, ValueAxes::Both, &notched(-2.0, Mods::NONE), false, WheelRule::Scaled), StepResult::Set(48.0));
    let mut nan = notched(1.0, Mods::NONE);
    nan.scroll = emath::Vec2::new(0.0, f32::NAN);
    assert_eq!(wheel_notches(&steps, ValueAxes::Both, &nan, false, WheelRule::Scaled), None, "a scroll that is not a number steps nothing");
    assert_eq!(wheel_step_by(&steps, ValueAxes::Both, &nan, false, WheelRule::Scaled), StepResult::Ignored);
    let mut nan_lines = notched(1.0, Mods::NONE);
    nan_lines.lines = emath::Vec2::new(0.0, f32::NAN);
    for rule in [WheelRule::Bar, WheelRule::Scaled] {
        assert_eq!(
            wheel_notches(&steps, ValueAxes::Both, &nan_lines, false, rule),
            None,
            "{rule:?}: a line count that is not a number steps nothing"
        );
    }
}

/// Invalid line counts are ignored on either axis; finite point and line shares keep their rule.
#[test]
fn wheel_notches_reject_nonfinite_line_counts() {
    use craft_keymap::Mods;
    let steps = ValueSteps::new(50.0, 0.0, 100.0, 1.0, 10.0);
    for horizontal in [false, true] {
        for rule in [WheelRule::Bar, WheelRule::Scaled] {
            for lines in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY, 0.0, 0.5, 2.0] {
                let mut wheel = notched(1.0, Mods::NONE);
                wheel.lines.y = lines;
                if horizontal {
                    wheel.scroll = emath::Vec2::new(wheel.scroll.y, 0.0);
                    wheel.lines = emath::Vec2::new(lines, 0.0);
                }
                let ignored = !lines.is_finite() || (rule == WheelRule::Bar && lines > 0.0 && lines < 1.0);
                let turn = wheel_notches(&steps, ValueAxes::Both, &wheel, false, rule);
                assert_eq!(turn.is_none(), ignored, "horizontal {horizontal}, {rule:?}, lines {lines}");
                let stepped = wheel_step_by(&steps, ValueAxes::Both, &wheel, false, rule);
                if ignored {
                    assert_eq!(stepped, StepResult::Ignored);
                } else {
                    assert!(matches!(stepped, StepResult::Set(value) if value > steps.value && value < steps.max));
                }
            }
        }
    }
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

/// A group head (0) over a line of three presets and a line of one, then a closed group (5): wrapped into columns.
struct Wrapped {
    open: [bool; 6],
}

impl NavOutline for Wrapped {
    fn len(&self) -> usize {
        6
    }
    fn depth(&self, at: usize) -> usize {
        usize::from(!matches!(at, 0 | 5))
    }
    fn has_children(&self, at: usize) -> bool {
        matches!(at, 0 | 5)
    }
    fn open(&self, at: usize) -> bool {
        self.open[at]
    }
    fn is_section(&self, _: usize) -> bool {
        false
    }
    fn enabled(&self, _: usize) -> bool {
        true
    }
    fn row_len(&self, row: usize) -> Option<usize> {
        [1, 3, 1, 1].get(row).copied()
    }
}

/// In a grouped list wrapped into columns, Right opens a closed group and Left closes an open one, as in the tree;
/// on a preset Left and Right step to the cell beside it and Up and Down to the line above or below.
#[test]
fn a_ragged_tree_opens_and_closes_its_groups_and_moves_between_cells() {
    let rows = Wrapped { open: [true, false, false, false, false, false] };
    let shape = NavShape::RaggedTree;
    let at = |lead: usize, mv: NavMove| step(shape, &rows, &mut NavState::at(lead), mv, MoveMods::PLAIN);
    assert_eq!(at(0, NavMove::Back), NavStep::Collapse(0), "Left closes an open group");
    assert_eq!(at(5, NavMove::Forward), NavStep::Expand(5), "Right opens a closed group");
    assert_eq!(at(2, NavMove::Forward), NavStep::Moved(3), "Right on a preset goes to the cell beside it");
    assert_eq!(at(2, NavMove::Back), NavStep::Moved(1));
    assert_eq!(at(2, NavMove::Down), NavStep::Moved(4), "Down goes to the line below");
    assert_eq!(at(1, NavMove::Up), NavStep::Moved(0), "Up from the first line reaches the head");
    assert_eq!(
        step(NavShape::RaggedGrid, &rows, &mut NavState::at(5), NavMove::Forward, MoveMods::PLAIN),
        NavStep::Stay,
        "a plain ragged grid keeps its moves"
    );
}

/// A page longer than the rows goes to the last row or the first one, up to the largest page a state holds.
#[test]
fn a_page_longer_than_a_grid_stops_at_its_first_and_last_rows() {
    let wrapped = Wrapped { open: [true; 6] };
    let flat = Rows::flat(7);
    let grids: [(NavShape, &dyn NavOutline, [usize; 4]); 2] =
        [(NavShape::RaggedGrid, &wrapped, [2, 5, 5, 0]), (NavShape::bounded_grid(3), &flat, [1, 6, 6, 0])];
    for (shape, outline, [from, last, back, first]) in grids {
        for page in [10, usize::MAX] {
            let go = |lead: usize, mv: NavMove| step(shape, outline, &mut NavState::at(lead).page(page), mv, MoveMods::PLAIN);
            assert_eq!(go(from, NavMove::PageDown), NavStep::Moved(last), "{shape:?}, a page of {page}: Page Down");
            assert_eq!(go(back, NavMove::PageUp), NavStep::Moved(first), "{shape:?}, a page of {page}: Page Up");
        }
    }
}
