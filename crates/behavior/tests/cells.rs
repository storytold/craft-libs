//! The shared cell-selection rules.

use craft_behavior::{CellAdvance, CellAt, CellDirection, CellRange, CellSelection, CellSpace, Positions, SelectionModel, keyed};

fn c(row: u32, column: u32) -> CellAt<u32> {
    CellAt::new(row, column)
}

fn r(a: (u32, u32), b: (u32, u32)) -> CellRange<u32> {
    CellRange::cells(c(a.0, a.1), c(b.0, b.1))
}

/// A rule that changes a selection with a `T`: a cell, a range or nothing.
type Rule<T> = fn(&mut CellSelection<u32>, T, &CellSpace<'_, u32>) -> bool;

/// A named rule, the stored selection it runs on, and the active cell and the only range after it.
type Move<'a> = (&'a str, &'a CellSelection<u32>, Rule<()>, CellAt<u32>, CellRange<u32>);

// Every rule that takes a cell takes one in the last column and refuses one past it, on the empty selection and on one
// that holds a cell.
#[test]
fn a_cell_past_the_last_column_is_refused() {
    let rows = Positions::new(4);
    let space = CellSpace::new(&rows, 3);
    let rules: [(&str, Rule<CellAt<u32>>); 4] =
        [("select", CellSelection::select), ("extend_to", CellSelection::extend_to), ("add", CellSelection::add), ("toggle", CellSelection::toggle)];
    for start in [CellSelection::default(), CellSelection::cell(c(1, 1))] {
        for (name, rule) in rules {
            let mut sel = start.clone();
            assert!(!rule(&mut sel, c(2, 3), &space), "{name} past the last column");
            assert_eq!(sel, start, "{name} past the last column");
            assert!(rule(&mut sel, c(2, 2), &space), "{name} in the last column");
            assert!(sel.placed(&rows).holds_cell(2, 2), "{name} in the last column");
        }
    }
}

// Every rule that takes a range cuts it at the last column and refuses one that lies past it.
#[test]
fn a_range_ends_at_the_last_column() {
    let rows = Positions::new(4);
    let space = CellSpace::new(&rows, 3);
    let rules: [(&str, Rule<CellRange<u32>>); 3] =
        [("select_range", CellSelection::select_range), ("add_range", CellSelection::add_range), ("extend_current", CellSelection::extend_current)];
    let inside = r((1, 1), (2, 2));
    for start in [CellSelection::default(), CellSelection::cell(c(1, 1))] {
        for (name, rule) in rules {
            for range in [inside.clone(), r((1, 1), (2, 3)), CellRange::new(1, 2, 1..u32::MAX, 1)] {
                let mut sel = start.clone();
                assert!(rule(&mut sel, range.clone(), &space), "{name} with {range:?}");
                assert_eq!(sel.current(), Some(&inside), "{name} with {range:?}");
            }
            let mut sel = start.clone();
            assert!(!rule(&mut sel, r((1, 3), (2, 4)), &space), "{name} past the last column");
            assert_eq!(sel, start, "{name} past the last column");
        }
    }
}

// The rules that take a range leave the selection as it is when the first or the last row of the range is not in the order.
#[test]
fn a_range_whose_end_row_left_the_order_is_refused() {
    let rows = keyed(&[10, 20, 30], |row| *row);
    let space = CellSpace::new(&rows, 3);
    let rules: [Rule<CellRange<u32>>; 3] = [CellSelection::select_range, CellSelection::add_range, CellSelection::extend_current];
    let stored = CellSelection::cell(c(20, 0));
    for range in [r((5, 1), (20, 2)), r((20, 1), (40, 2))] {
        for rule in rules {
            let mut sel = stored.clone();
            assert!(!rule(&mut sel, range.clone(), &space), "{range:?}");
            assert_eq!(sel, stored, "{range:?}");
        }
    }
}

// The rules run a selection of six columns in a table that now has three: the active cell and the anchor are in the last
// column, a range ends there, and a range that lay past it is gone.
#[test]
fn a_stored_selection_goes_to_the_last_column_of_a_narrower_table() {
    let rows = Positions::new(8);
    let space = CellSpace::new(&rows, 3);
    let cell = CellSelection::cell(c(2, 5));
    let block = CellSelection::from_ranges(vec![r((0, 4), (0, 5)), r((2, 1), (4, 5))], c(2, 5)).unwrap();
    let read = |sel: &CellSelection<u32>| (sel.active_at(&space), sel.bounds(&space), sel.head(&space));
    assert_eq!(read(&cell), (Some(c(2, 2)), Some(r((2, 2), (2, 2))), Some(c(2, 2))));
    assert_eq!(read(&block), (Some(c(2, 2)), Some(r((2, 1), (4, 2))), Some(c(4, 1))));
    let moves: [Move; 8] = [
        ("Left", &cell, |sel, (), space| sel.step(CellDirection::Left, space), c(2, 1), r((2, 1), (2, 1))),
        ("Right", &cell, |sel, (), space| sel.step(CellDirection::Right, space), c(2, 2), r((2, 2), (2, 2))),
        ("Shift+Left", &cell, |sel, (), space| sel.extend(CellDirection::Left, space), c(2, 2), r((2, 1), (2, 2))),
        ("Shift+Down", &block, |sel, (), space| sel.extend(CellDirection::Down, space), c(2, 2), r((2, 1), (5, 2))),
        ("Shift+click", &cell, |sel, (), space| sel.extend_to(c(4, 0), space), c(2, 2), r((2, 0), (4, 2))),
        ("Enter", &cell, |sel, (), space| sel.advance(CellAdvance::Enter, false, space), c(3, 2), r((3, 2), (3, 2))),
        ("Tab", &block, |sel, (), space| sel.advance(CellAdvance::Tab, false, space), c(3, 1), r((2, 1), (4, 2))),
        ("Tab at the edge", &cell, |sel, (), space| sel.advance(CellAdvance::Tab, false, space), c(2, 2), r((2, 2), (2, 2))),
    ];
    for (name, stored, rule, active, range) in moves {
        let mut sel = stored.clone();
        assert!(rule(&mut sel, (), &space), "{name}");
        assert_eq!((sel.active(), sel.ranges()), (Some(&active), [range].as_slice()), "{name}");
    }
    // A Tab that wraps to the only cell shown moves an active cell whose column is gone.
    let hidden = |row| row == 2;
    let mut wrapped = CellSelection::from_ranges(vec![r((1, 0), (2, 1))], c(1, 1)).unwrap();
    assert!(wrapped.advance(CellAdvance::Tab, false, &CellSpace::new(&rows, 1).hidden_rows(&hidden)));
    assert_eq!(wrapped.active(), Some(&c(1, 0)));
    // Tab stores the relocated active cell even when no cell in the range is selectable.
    let mut refused = block.clone();
    assert!(refused.advance(CellAdvance::Tab, false, &space.selectable(&|_| false)));
    assert_eq!(refused.active(), Some(&c(2, 2)));
    // Enter does not go back to the column that a run of Tabs started in when that column is gone.
    let mut tabbed = CellSelection::cell(c(2, 4));
    assert!(tabbed.advance(CellAdvance::Tab, false, &CellSpace::new(&rows, 6)));
    assert!(tabbed.advance(CellAdvance::Enter, false, &space));
    assert_eq!(tabbed.active(), Some(&c(3, 2)));
    // A merged cell in the last column is active as a whole.
    let merges = [r((2, 1), (3, 2))];
    let merged = space.merges(&merges);
    let mut sel = CellSelection::cell(c(3, 5));
    assert_eq!(sel.active_at(&merged), Some(c(2, 1)));
    assert!(sel.step(CellDirection::Down, &merged));
    assert_eq!(sel.active(), Some(&c(4, 1)));
    // A rule that refuses its cell leaves the stored selection as it is.
    let unlocked = |cell| cell != c(0, 0);
    let mut sel = cell.clone();
    assert!(!sel.toggle(c(0, 0), &space.selectable(&unlocked)));
    assert_eq!(sel, cell);
}

// A selection by position moves into a table that lost rows or columns and stays as it is in one that holds it.
#[test]
fn a_selection_by_position_fits_a_smaller_table() {
    let cell = |row, column| CellSelection::cell(c(row, column));
    let several = |ranges: &[CellRange<u32>], active| CellSelection::from_ranges(ranges.to_vec(), active).unwrap();
    let cases = [
        (4, cell(3, 2), cell(3, 2)),
        (4, cell(2, 3), cell(2, 2)),
        (4, cell(4, 1), cell(3, 1)),
        (4, cell(8, 5), cell(3, 2)),
        (4, several(&[r((0, 0), (9, 0)), r((2, 1), (9, 5))], c(2, 1)), several(&[r((0, 0), (3, 0)), r((2, 1), (3, 2))], c(2, 1))),
        // A range with no cell left: another one than the current range, and the current range.
        (4, several(&[r((6, 0), (9, 1)), r((0, 0), (1, 1))], c(0, 0)), several(&[r((0, 0), (1, 1))], c(0, 0))),
        (4, several(&[r((0, 0), (1, 1)), r((6, 0), (9, 1))], c(6, 0)), cell(3, 0)),
        (4, CellSelection::default(), CellSelection::default()),
        (0, cell(2, 5), cell(2, 5)),
    ];
    for (row_count, before, after) in cases {
        let rows = Positions::new(row_count);
        let mut sel = before.clone();
        let changed = sel.fit(&CellSpace::new(&rows, 3));
        assert_eq!((&sel, changed), (&after, before != after), "{before:?} in {row_count} rows");
    }
    let rows = Positions::new(4);
    let (wide, narrow) = (CellSpace::new(&rows, 6), CellSpace::new(&rows, 3));
    // A run of Tabs from a column that went is over, also when the column comes back.
    let mut sel = cell(0, 3);
    assert!(sel.advance(CellAdvance::Tab, true, &wide) && sel.fit(&narrow));
    assert!(sel.advance(CellAdvance::Enter, false, &wide));
    assert_eq!(sel.active(), Some(&c(1, 2)));
    // A merged cell that reaches past the table ends at its edge, and so does a range that covers it.
    let merges = [r((1, 1), (2, 4))];
    let merged = narrow.merges(&merges);
    let mut sel = cell(2, 4);
    assert!(sel.fit(&merged));
    assert_eq!((sel.active(), sel.ranges()), (Some(&c(1, 1)), [r((1, 1), (2, 2))].as_slice()));
    assert!(sel.select(c(0, 0), &merged) && sel.extend_to(c(1, 1), &merged));
    assert_eq!(sel.ranges(), [r((0, 0), (2, 2))]);
    // A merged cell in the last column takes the active cell out of the range that held it, and is selected alone.
    let tall = [r((0, 2), (3, 2))];
    let mut sel = several(&[r((1, 1), (3, 5))], c(3, 5));
    assert!(sel.fit(&narrow.merges(&tall)));
    assert_eq!((sel.active(), sel.ranges()), (Some(&c(0, 2)), tall.as_slice()));
}

// The cells that Cmd+click took out of the ranges stay out of what is left of them in a narrower table, where the next
// Cmd+click takes out another one. The cell taken out last stays active, also outside the current range.
#[test]
fn cells_taken_out_stay_out_in_a_narrower_table() {
    let rows = Positions::new(4);
    let (wide, narrow) = (CellSpace::new(&rows, 6), CellSpace::new(&rows, 3));
    let mut stored = CellSelection::from_ranges(vec![r((0, 0), (1, 1)), r((0, 4), (0, 5)), r((0, 2), (3, 5))], c(0, 2)).unwrap();
    assert!(stored.toggle(c(1, 3), &wide) && stored.toggle(c(1, 1), &wide));
    let left = [r((0, 0), (1, 1)), r((0, 2), (3, 2))];
    let mut fitted = stored.clone();
    assert!(fitted.fit(&narrow));
    let mut clicked = stored;
    assert!(clicked.toggle(c(2, 2), &narrow));
    for (sel, out) in [(fitted, vec![c(1, 1)]), (clicked, vec![c(1, 1), c(2, 2)])] {
        assert_eq!((sel.ranges(), sel.current(), sel.toggled(), sel.active()), (left.as_slice(), Some(&left[1]), out.as_slice(), out.last()));
    }
}

// Cmd+click takes out the cell that is selected in place of a lost one, and the other ranges stay. It selects that cell
// when Cmd+click took out the lost one, and changes nothing where the user may not select it.
#[test]
fn a_toggle_takes_out_the_cell_selected_in_place_of_a_lost_one() {
    let rows = Positions::new(4);
    let (wide, narrow) = (CellSpace::new(&rows, 6), CellSpace::new(&rows, 3));
    let (lost, shown) = (c(2, 5), c(2, 2));
    for others in [vec![], vec![CellRange::cell(c(0, 0))]] {
        let with = |cell| [others.as_slice(), &[CellRange::cell(cell)]].concat();
        let stored = CellSelection::from_ranges(with(lost), lost).unwrap();
        assert_eq!((stored.fitted_active(&wide), stored.fitted_active(&narrow)), (None, Some(shown)));

        let mut sel = stored.clone();
        assert!(!sel.toggle(shown, &CellSpace::new(&rows, 3).selectable(&|_| false)));
        assert_eq!(sel, stored);
        assert!(sel.toggle(shown, &narrow));
        assert_eq!((sel.ranges(), sel.current(), sel.toggled()), (with(shown).as_slice(), Some(&CellRange::cell(shown)), [shown].as_slice()));

        let mut taken_out = stored;
        assert!(taken_out.toggle(lost, &wide));
        assert_eq!(taken_out.fitted_active(&narrow), None);
        assert!(taken_out.toggle(shown, &narrow));
        assert_eq!((taken_out.ranges(), taken_out.toggled()), (with(shown).as_slice(), [].as_slice()));
        assert_eq!((taken_out.current(), taken_out.active()), (Some(&CellRange::cell(shown)), Some(&shown)));
    }
    let mut sel = CellSelection::range(r((2, 0), (2, 5)));
    assert!(sel.toggle(shown, &wide));
    assert!(sel.toggle(lost, &wide));
    assert!(sel.toggle(lost, &wide));
    assert_eq!(sel.active(), Some(&lost));
    assert_eq!(sel.fitted_active(&narrow), None);
}

/// A rule that adds to the selection.
type Adds = fn(&mut CellSelection<u32>, &CellSpace<'_, u32>) -> bool;

// Cmd+click on a cell or a header keeps what is selected: the other ranges, the cell selected in place of a lost one, and
// the cells taken out, which a new range selects again only when it holds them. Shift and a drag from the new cell keep
// them too.
#[test]
fn cmd_click_keeps_the_rest_of_the_selection() {
    let rows = Positions::new(4);
    let (wide, narrow) = (CellSpace::new(&rows, 6), CellSpace::new(&rows, 3));
    let (block, shown, new) = (r((0, 0), (1, 1)), CellRange::cell(c(2, 2)), CellRange::cell(c(3, 0)));
    // A lost cell after a block, the block with its first cell taken out beside another range, and that alone.
    let replaced = CellSelection::from_ranges(vec![block.clone(), CellRange::cell(c(2, 5))], c(2, 5)).unwrap();
    let mut taken_out = CellSelection::from_ranges(vec![block.clone(), shown.clone()], c(2, 2)).unwrap();
    assert!(taken_out.toggle(c(0, 0), &wide));
    let mut alone = CellSelection::range(block.clone());
    assert!(alone.toggle(c(0, 0), &wide));
    let cell: Adds = |sel, space| sel.toggle(c(3, 0), space);
    let line: Adds = |sel, space| sel.add_range(r((3, 0), (3, 5)), space);
    let column: Adds = |sel, space| sel.add_range(r((0, 0), (3, 0)), space);
    let dragged: Adds = |sel, space| sel.toggle(c(3, 0), space) && sel.extend_to(c(3, 1), space);
    let stepped: Adds = |sel, space| sel.toggle(c(3, 0), space) && sel.extend(CellDirection::Right, space);
    let headers: Adds = |sel, space| sel.add_range(r((3, 0), (3, 5)), space) && sel.extend_current(r((2, 0), (3, 5)), space);
    let both = [block.clone(), shown.clone()];
    let out = c(0, 0);
    // The selection, the rule, the ranges that stay, the new one, and the cells that stay out.
    let cases = [
        ("a cell beside a replaced one", &replaced, cell, &both[..], new.clone(), vec![]),
        ("a line beside a replaced one", &replaced, line, &both[..], r((3, 0), (3, 2)), vec![]),
        ("a cell beside one taken out", &taken_out, cell, &both[..], new.clone(), vec![out]),
        ("a cell beside one taken out of the only range", &alone, cell, &both[..1], new, vec![out]),
        ("a line beside one taken out", &taken_out, line, &both[..], r((3, 0), (3, 2)), vec![out]),
        ("a column over one taken out", &taken_out, column, &both[..], r((0, 0), (3, 0)), vec![]),
        ("a drag from the new cell", &taken_out, dragged, &both[..], r((3, 0), (3, 1)), vec![out]),
        ("a step from the new cell", &taken_out, stepped, &both[..], r((3, 0), (3, 1)), vec![out]),
        ("a drag over headers", &taken_out, headers, &both[..], r((2, 0), (3, 2)), vec![out]),
    ];
    for (what, before, rule, stay, added, toggled) in cases {
        let mut sel = before.clone();
        assert!(rule(&mut sel, &narrow), "{what}");
        assert_eq!(sel.ranges(), [stay, std::slice::from_ref(&added)].concat(), "{what}");
        assert_eq!((sel.current(), sel.toggled()), (Some(&added), toggled.as_slice()), "{what}");
    }
    // The cell selected in place of a lost one also stays when Cmd+click takes out another cell.
    let mut sel = replaced;
    assert!(sel.toggle(out, &narrow));
    assert_eq!((sel.ranges(), sel.toggled()), (both.as_slice(), [out].as_slice()));
}

// Cmd+click keeps the other ranges when the row of the active cell left the order.
#[test]
fn cmd_click_keeps_the_ranges_whose_rows_are_still_there() {
    let (all, fewer) = (Positions::new(4), Positions::new(3));
    let block = r((0, 0), (1, 1));
    let mut sel = CellSelection::from_ranges(vec![block.clone(), r((3, 2), (3, 2))], c(3, 2)).unwrap();
    assert_eq!(sel.active_at(&CellSpace::new(&all, 3)), Some(c(3, 2)));
    assert!(sel.toggle(c(2, 0), &CellSpace::new(&fewer, 3)));
    assert_eq!(sel.ranges(), [block, r((2, 0), (2, 0))]);
}

// A step from past the last row or column goes the way it goes from the nearest cell.
#[test]
fn a_step_from_past_the_table_starts_at_the_nearest_cell() {
    let (rows, no_rows) = (Positions::new(4), Positions::new(0));
    let space = CellSpace::new(&rows, 3);
    for (from, nearest) in [(c(1, 3), c(1, 2)), (c(4, 1), c(3, 1)), (c(9, 9), c(3, 2)), (c(3, 2), c(3, 2))] {
        assert_eq!(space.nearest(from), Some(nearest), "{from:?}");
        for direction in [CellDirection::Up, CellDirection::Down, CellDirection::Left, CellDirection::Right] {
            assert_eq!(space.neighbour(from, direction), space.neighbour(nearest, direction), "{direction:?} from {from:?}");
        }
        for back in [false, true] {
            assert_eq!(space.next_in_reading_order(from, back), space.next_in_reading_order(nearest, back), "from {from:?}, back {back}");
        }
    }
    assert_eq!((space.neighbour(c(1, 3), CellDirection::Left), space.next_in_reading_order(c(1, 3), true)), (Some(c(1, 1)), Some(c(1, 1))));
    let empty = CellSpace::new(&no_rows, 3);
    assert_eq!((empty.nearest(c(0, 0)), empty.neighbour(c(0, 0), CellDirection::Down)), (None, None));
}

// A range grows over a merge it crosses and again over a merge that one reaches; whole columns
// stay as they are in `CellSpace::cover`. In a narrower table a merge ends at the last column, and a merge past it
// takes no part.
#[test]
fn ranges_grow_over_merged_cells_but_whole_lines_stay() {
    let merges = [r((1, 1), (2, 2)), r((3, 3), (3, 5))];
    let rows = Positions::new(10);
    let space = CellSpace::new(&rows, 8).merges(&merges);
    // B2:C3 holds the first merge; D4:F4 touches it only through the second merge.
    assert_eq!(space.cover(r((0, 0), (1, 1))), r((0, 0), (2, 2)));
    assert_eq!(space.cover(r((2, 2), (3, 3))), r((1, 1), (3, 5)));
    let whole = space.whole_columns(1, 1).expect("the grid has rows");
    assert_eq!(space.cover(whole.clone()), whole);
    assert_eq!(space.cover(space.whole_rows(1, 1)), space.whole_rows(1, 1));
    let merges = [r((1, 1), (1, 4)), r((3, 3), (5, 4))];
    let narrow = CellSpace::new(&rows, 3).merges(&merges);
    assert_eq!(narrow.cover(r((0, 0), (3, 1))), r((0, 0), (3, 2)));
    assert_eq!((narrow.merge_at(c(1, 2)), narrow.merge_at(c(1, 3))), (Some(r((1, 1), (1, 2))), None));
    let short_rows = Positions::new(3);
    let merges = [r((1, 1), (4, 2))];
    let short = CellSpace::new(&short_rows, 8).merges(&merges);
    assert_eq!(short.cover(r((0, 0), (1, 1))), r((0, 0), (2, 2)));
}

// A stored selection with ranges but no active cell is refused, and so is an active cell with no ranges, where
// `advance` would otherwise index past the end; a stored selection keeps its order and current range through a
// round trip. The empty selection loads.
#[test]
fn a_stored_selection_is_checked_on_the_way_in() {
    assert_eq!(serde_json::from_str::<CellSelection<u32>>(r#"{"ranges":[]}"#).unwrap(), CellSelection::default());
    let no_ranges = r#"{"ranges":[],"active":{"row":0,"column":0},"anchor":{"row":0,"column":0}}"#;
    assert!(serde_json::from_str::<CellSelection<u32>>(no_ranges).is_err());
    let no_active = r#"{"ranges":[{"start":{"row":0,"column":0},"end":{"row":1,"column":1}}]}"#;
    assert!(serde_json::from_str::<CellSelection<u32>>(no_active).is_err());
    let outside = r#"{"ranges":[{"start":{"row":0,"column":0},"end":{"row":1,"column":1}}],"active":{"row":0,"column":4}}"#;
    assert!(serde_json::from_str::<CellSelection<u32>>(outside).is_err());
    let rows = Positions::new(10);
    let space = CellSpace::new(&rows, 10);
    let mut sel = CellSelection::from_ranges(vec![r((2, 2), (3, 3)), r((6, 6), (6, 7))], c(6, 6)).unwrap();
    sel.advance(CellAdvance::Tab, true, &space);
    let back: CellSelection<u32> = serde_json::from_str(&serde_json::to_string(&sel).unwrap()).unwrap();
    assert_eq!(back, sel);
}

// Cmd+click takes out a held cell between the first and last row of a range, which `apply` cannot see without the
// order, and the row stays selected while another of its cells is.
#[test]
fn toggle_takes_out_a_cell_between_the_rows_of_a_range() {
    let rows = Positions::new(20);
    let space = CellSpace::new(&rows, 6);
    let mut sel = CellSelection::<u32>::default();
    sel.select(c(2, 1), &space);
    sel.extend_to(c(9, 2), &space);
    assert!(sel.toggle(c(5, 1), &space));
    assert_eq!(sel.ranges().len(), 1);
    let placed = sel.placed(&rows);
    assert_eq!((placed.holds_cell(5, 1), placed.holds_cell(5, 2), placed.holds_row(5)), (false, true, true));
    assert!(sel.toggle(c(5, 2), &space));
    assert!(!sel.placed(&rows).holds_row(5));
    assert!(sel.toggle(c(5, 2), &space));
    assert!(sel.toggle(c(12, 4), &space));
    assert_eq!(sel.ranges().len(), 2);
}
