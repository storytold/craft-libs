//! The shared cell-selection rules.

use craft_behavior::{CellAdvance, CellAt, CellDirection, CellRange, CellSelection, CellSpace, Positions, SelectionChange, SelectionModel, keyed};

fn c(row: u32, column: u32) -> CellAt<u32> {
    CellAt::new(row, column)
}

fn r(a: (u32, u32), b: (u32, u32)) -> CellRange<u32> {
    CellRange::cells(c(a.0, a.1), c(b.0, b.1))
}

/// A rule that changes a selection with a `T`: a cell, a range or nothing.
type Rule<T> = fn(&mut CellSelection<u32>, T, &CellSpace<'_, u32>) -> bool;

/// A rule with its cell or range already chosen.
type Step = fn(&mut CellSelection<u32>, &CellSpace<'_, u32>) -> bool;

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
// Cmd+click takes out another one. The cell taken out last stays active, and the range that holds it stays current.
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
    for (sel, current, out) in [(fitted, 0, vec![c(1, 1)]), (clicked, 1, vec![c(1, 1), c(2, 2)])] {
        assert_eq!((sel.ranges(), sel.current(), sel.toggled(), sel.active()), (left.as_slice(), Some(&left[current]), out.as_slice(), out.last()));
    }
}

/// `sel` stored as JSON and loaded again.
fn reloaded(sel: &CellSelection<u32>) -> CellSelection<u32> {
    serde_json::from_str(&serde_json::to_string(sel).unwrap()).unwrap()
}

// Cmd+click on a selected cell makes the range that holds it the current one: the selection loads again, and
// Shift+arrow and Tab go on in that range and keep the others. A cell in several ranges stays in the current one, or
// else goes with the range added last.
#[test]
fn a_cell_taken_out_makes_its_range_the_current_one() {
    let rows = Positions::new(10);
    let space = CellSpace::new(&rows, 10);
    let apart = [r((0, 0), (1, 1)), r((1, 3), (2, 4))];
    let mut sel = CellSelection::from_ranges(apart.to_vec(), c(1, 3)).unwrap();
    assert!(sel.toggle(c(0, 0), &space));
    assert_eq!((sel.ranges(), sel.current(), sel.active()), (apart.as_slice(), Some(&apart[0]), Some(&c(0, 0))));
    assert_eq!(reloaded(&sel), sel);
    let mut extended = sel.clone();
    assert!(extended.extend(CellDirection::Right, &space));
    assert_eq!(extended.ranges(), [r((0, 0), (1, 2)), apart[1].clone()]);
    assert!(sel.advance(CellAdvance::Tab, false, &space));
    assert_eq!((sel.ranges(), sel.active(), sel.toggled()), (apart.as_slice(), Some(&c(0, 1)), [c(0, 0)].as_slice()));

    let over = [r((0, 0), (4, 4)), r((1, 1), (5, 5)), r((3, 3), (3, 3))];
    for (cell, current) in [(c(3, 3), 2), (c(4, 4), 1), (c(0, 4), 0)] {
        let mut sel = CellSelection::from_ranges(over.to_vec(), c(3, 3)).unwrap();
        assert!(sel.toggle(cell, &space) && !sel.placed(&rows).holds_cell(cell.row as usize, cell.column));
        assert_eq!((sel.ranges(), sel.current()), (over.as_slice(), Some(&over[current])), "{cell:?}");
    }
}

// A cell that Cmd+click took out stays out while the other rules add ranges and extend them elsewhere, and a range that
// goes over it selects it again.
#[test]
fn a_cell_stays_out_until_a_range_goes_over_it() {
    let rows = Positions::new(6);
    let space = CellSpace::new(&rows, 6);
    let mut out = CellSelection::range(r((0, 0), (1, 1)));
    assert!(out.toggle(c(1, 1), &space));
    let after = |rules: &[Step]| {
        let mut sel = out.clone();
        for rule in rules {
            assert!(rule(&mut sel, &space));
        }
        let placed = sel.placed(&rows);
        assert!(placed.holds_cell(0, 0), "the other cells stay selected");
        placed.holds_cell(1, 1)
    };
    assert!(!after(&[|sel, space| sel.add(c(4, 4), space)]), "a Cmd+click on another cell");
    assert!(!after(&[|sel, space| sel.add_range(r((3, 0), (3, 5)), space)]), "a Cmd+click on the header of another row");
    assert!(!after(&[|sel, space| sel.add(c(4, 4), space), |sel, space| sel.extend_to(c(2, 2), space)]), "a Shift+click beside it");
    assert!(!after(&[|sel, space| sel.add(c(4, 4), space), |sel, space| sel.extend(CellDirection::Up, space)]), "a Shift+arrow elsewhere");
    assert!(after(&[|sel, space| sel.add(c(4, 4), space), |sel, space| sel.extend_to(c(1, 1), space)]), "a Shift+click on it");
    assert!(after(&[|sel, space| sel.add_range(r((1, 0), (1, 5)), space)]), "a Cmd+click on the header of its row");
    assert!(after(&[|sel, space| sel.extend_current(r((0, 0), (5, 1)), space)]), "a Shift+click on the header of its column");
}

// Tab and Enter go over a cell that Cmd+click took out. When only one cell of the ranges is left, they move on from it as
// from a single cell.
#[test]
fn tab_goes_over_a_cell_taken_out() {
    let rows = Positions::new(4);
    let space = CellSpace::new(&rows, 4);
    let mut sel = CellSelection::from_ranges(vec![r((3, 3), (3, 3)), r((0, 0), (0, 2))], c(0, 0)).unwrap();
    assert!(sel.toggle(c(0, 1), &space));
    let mut visited = Vec::new();
    for _ in 0..4 {
        assert!(sel.advance(CellAdvance::Tab, false, &space));
        visited.extend(sel.active().copied());
    }
    assert_eq!(visited, [c(0, 2), c(3, 3), c(0, 0), c(0, 2)]);
    for (along, next) in [(CellAdvance::Tab, c(1, 1)), (CellAdvance::Enter, c(2, 0))] {
        let mut sel = CellSelection::range(r((1, 0), (1, 1)));
        assert!(sel.toggle(c(1, 1), &space));
        assert!(sel.advance(along, false, &space));
        assert_eq!(sel.active(), Some(&c(1, 0)), "{along:?} goes to the cell that is left");
        assert!(sel.advance(along, false, &space));
        assert_eq!((sel.active(), sel.ranges()), (Some(&next), [CellRange::cell(next)].as_slice()), "{along:?} from the cell that is left");
    }
    // The cell that is left can lie in two ranges.
    let mut sel = CellSelection::from_ranges(vec![r((0, 0), (0, 1)), r((0, 1), (0, 2))], c(0, 1)).unwrap();
    assert!(sel.toggle(c(0, 0), &space) && sel.toggle(c(0, 2), &space));
    assert!(sel.advance(CellAdvance::Tab, false, &space));
    assert_eq!((sel.active(), sel.ranges().len()), (Some(&c(0, 1)), 2), "Tab goes to the cell that is left");
    assert!(sel.advance(CellAdvance::Tab, false, &space));
    assert_eq!((sel.active(), sel.ranges()), (Some(&c(0, 2)), [CellRange::cell(c(0, 2))].as_slice()), "Tab from the cell in two ranges");
}

// Tab to the next cell reads none of the hidden rows that the range starts with.
#[test]
fn tab_to_an_adjacent_cell_does_not_scan_the_hidden_prefix() {
    let rows = Positions::new(1000);
    let prefix_reads = std::cell::Cell::new(0);
    let hidden = |row| {
        let hidden = row < 900;
        prefix_reads.set(prefix_reads.get() + usize::from(hidden));
        hidden
    };
    let space = CellSpace::new(&rows, 4).hidden_rows(&hidden);
    let range = r((0, 0), (999, 3));
    let mut sel = CellSelection::range(range.clone());
    assert!(sel.toggle(c(900, 1), &space));
    prefix_reads.set(0);
    assert!(sel.advance(CellAdvance::Tab, false, &space));
    assert_eq!((sel.active(), sel.current()), (Some(&c(900, 2)), Some(&range)));
    assert_eq!(prefix_reads.get(), 0, "Tab starts from the active cell");
}

// A Tab or an Enter that finds no other cell reads a hidden line once for each walk over a range, and not once for each of
// its cells: with one cell shown, and with one column (row) shown of which a single cell is selectable.
#[test]
fn a_walk_passes_hidden_lines_as_a_whole() {
    const LINES: u32 = 2000;
    let rows = Positions::new(LINES);
    let shown = c(LINES / 2, LINES / 2);
    let all = r((0, 0), (LINES - 1, LINES - 1));
    for (along, hides_rows, hides_columns) in
        [(CellAdvance::Tab, true, true), (CellAdvance::Enter, true, true), (CellAdvance::Tab, false, true), (CellAdvance::Enter, true, false)]
    {
        for back in [false, true] {
            let what = format!("{along:?}, back {back}, hidden rows {hides_rows}, hidden columns {hides_columns}");
            let reads = std::cell::Cell::new(0_u32);
            let read = |hidden: bool| {
                reads.set(reads.get() + 1);
                assert!(reads.get() < 50 * LINES, "{what}: the walk reads the hidden lines again for each cell");
                hidden
            };
            let hidden_row = |row: u32| read(hides_rows && row != shown.row);
            let hidden_column = |column: u32| read(hides_columns && column != shown.column);
            let taken_out = c(0, 0);
            let selectable = |cell: CellAt<u32>| cell == shown || cell == taken_out;
            let space = CellSpace::new(&rows, LINES).hidden_rows(&hidden_row).hidden_columns(&hidden_column).selectable(&selectable);
            let mut sel = CellSelection::from_ranges(vec![all.clone(), all.clone()], shown).unwrap();
            assert!(sel.toggle(taken_out, &space), "{what}");
            assert!(sel.advance(along, back, &space), "{what}");
            assert_eq!(sel.active(), Some(&shown), "{what}: the walk goes to the cell that shows");
            reads.set(0);
            assert!(!sel.advance(along, back, &space), "{what}");
            assert_eq!(sel.active(), Some(&shown), "{what}: no other cell shows");
        }
    }
}

// The walk visits the cells that show in the order of its lines, over hidden lines and over a shown line on which it may
// not stop, and goes on at the other end of the range.
#[test]
fn a_walk_visits_the_shown_cells_in_order() {
    let rows = Positions::new(5);
    let hidden = |line: u32| line == 1;
    let selectable = |cell: CellAt<u32>| cell.row != 2 && cell.column != 2;
    let space = CellSpace::new(&rows, 5).hidden_rows(&hidden).hidden_columns(&hidden).selectable(&selectable);
    let by_rows = [c(0, 0), c(0, 3), c(0, 4), c(3, 0), c(3, 3), c(3, 4), c(4, 0), c(4, 3), c(4, 4)];
    let by_columns = [c(0, 0), c(3, 0), c(4, 0), c(0, 3), c(3, 3), c(4, 3), c(0, 4), c(3, 4), c(4, 4)];
    for (along, order) in [(CellAdvance::Tab, by_rows), (CellAdvance::Enter, by_columns)] {
        for back in [false, true] {
            let mut wanted = order.to_vec();
            if back {
                wanted[1..].reverse();
            }
            wanted.rotate_left(1);
            let mut sel = CellSelection::range(r((0, 0), (4, 4)));
            let mut visited = Vec::new();
            for _ in 0..order.len() {
                assert!(sel.advance(along, back, &space), "{along:?}, back {back}");
                visited.extend(sel.active().copied());
            }
            assert_eq!(visited, wanted, "{along:?}, back {back}");
        }
    }
}

// Cmd+click anywhere on a merged cell takes the whole cell out, and the next one anywhere on it selects it again, also
// when its parts were taken out before they were merged.
#[test]
fn a_merged_cell_is_taken_out_as_one() {
    let rows = Positions::new(5);
    let merges = [r((1, 1), (2, 2))];
    let plain = CellSpace::new(&rows, 5);
    let merged = plain.merges(&merges);
    let mut sel = CellSelection::range(r((0, 0), (3, 3)));
    assert!(sel.toggle(c(2, 2), &merged));
    assert_eq!((sel.active(), sel.toggled()), (Some(&c(1, 1)), [c(1, 1)].as_slice()));
    assert!(sel.toggle(c(1, 2), &merged));
    assert_eq!((sel.active(), sel.toggled()), (Some(&c(1, 1)), [].as_slice()));
    assert!(sel.toggle(c(1, 2), &plain) && sel.toggle(c(2, 1), &plain));
    assert!(sel.toggle(c(2, 2), &merged));
    assert!(sel.toggled().is_empty(), "{:?}", sel.toggled());
}

// A range that replaces the current one takes the active cell and the anchor with it when it does not hold them.
#[test]
fn a_replaced_range_holds_the_active_cell() {
    let rows = Positions::new(6);
    let space = CellSpace::new(&rows, 6);
    let mut sel = CellSelection::range(r((3, 3), (4, 4)));
    assert!(sel.advance(CellAdvance::Tab, false, &space));
    for (range, cell) in [(r((0, 4), (5, 5)), c(3, 4)), (r((0, 1), (1, 2)), c(0, 1))] {
        assert!(sel.extend_current(range.clone(), &space));
        assert_eq!((sel.ranges(), sel.active(), sel.anchor_cell()), ([range].as_slice(), Some(&cell), Some(&cell)));
        assert_eq!(reloaded(&sel), sel);
    }
}

// An anchor whose column left goes to the active cell when the nearest cell lies outside the current range, in a merged
// cell that starts above it. Shift+arrow then goes on from the active cell, in a selection that `fit` moved into the
// narrower table and in one that the rule places there itself.
#[test]
fn an_anchor_outside_the_current_range_goes_to_the_active_cell() {
    let rows = Positions::new(6);
    let merges = [r((1, 1), (2, 2))];
    let narrow = CellSpace::new(&rows, 3).merges(&merges);
    let mut stored = CellSelection::default();
    stored.apply(SelectionChange::Cells(r((2, 5), (4, 1))));
    assert_eq!((stored.anchor_cell(), stored.active()), (Some(&c(2, 5)), Some(&c(4, 1))), "premise: they are at two corners");
    let mut fitted = stored.clone();
    assert!(fitted.fit(&narrow));
    assert_eq!(fitted.anchor_cell(), Some(&c(4, 1)));
    for (name, mut sel) in [("fitted", fitted), ("placed by the rule", stored)] {
        assert!(sel.extend(CellDirection::Down, &narrow), "{name}");
        assert_eq!((sel.ranges(), sel.active(), sel.anchor_cell()), ([r((3, 1), (4, 2))].as_slice(), Some(&c(4, 1)), Some(&c(4, 1))), "{name}");
    }
}

// A click on the active cell ends a run of Tabs and reports it, so that the next Enter stays in the column.
#[test]
fn a_click_on_the_active_cell_ends_a_run_of_tabs() {
    let rows = Positions::new(4);
    let space = CellSpace::new(&rows, 4);
    let mut sel = CellSelection::cell(c(0, 0));
    assert!(sel.advance(CellAdvance::Tab, false, &space));
    assert!(sel.select(c(0, 1), &space));
    assert!(!sel.select(c(0, 1), &space), "a second click changes nothing");
    assert!(sel.advance(CellAdvance::Enter, false, &space));
    assert_eq!(sel.active(), Some(&c(1, 1)));
}

// No rule makes a cell active that is not selectable: an arrow goes over it, and a click there changes nothing. A merged
// cell counts by its first cell, whichever of its cells the arrow or the click reaches.
#[test]
fn no_rule_lands_on_a_cell_that_is_not_selectable() {
    let rows = Positions::new(6);
    let unlocked = |cell: CellAt<u32>| cell.row != 2 && cell != c(3, 0);
    let merges = [r((2, 1), (3, 1)), r((4, 2), (5, 2))];
    let space = CellSpace::new(&rows, 3).merges(&merges).selectable(&unlocked);
    for (from, direction, to) in [
        (c(1, 2), CellDirection::Down, Some(c(3, 2))),
        (c(1, 0), CellDirection::Down, Some(c(4, 0))),
        (c(1, 1), CellDirection::Down, Some(c(4, 1))),
        (c(4, 1), CellDirection::Up, Some(c(1, 1))),
        (c(3, 2), CellDirection::Left, None),
        (c(4, 1), CellDirection::Right, Some(c(4, 2))),
    ] {
        assert_eq!(space.neighbour(from, direction), to, "{direction:?} from {from:?}");
    }
    assert_eq!(space.next_in_reading_order(c(1, 2), false), Some(c(3, 2)));
    let rules: [(&str, Rule<CellAt<u32>>); 3] = [("select", CellSelection::select), ("add", CellSelection::add), ("toggle", CellSelection::toggle)];
    let start = CellSelection::range(r((1, 0), (4, 2)));
    for (name, rule) in rules {
        for cell in [c(2, 0), c(2, 1), c(3, 1), c(3, 0)] {
            let mut sel = start.clone();
            assert_eq!((space.landing(&cell), rule(&mut sel, cell, &space)), (None, false), "{name} at {cell:?}");
            assert_eq!(sel, start, "{name} at {cell:?}");
        }
        let mut sel = start.clone();
        assert!(rule(&mut sel, c(5, 2), &space), "{name}");
        assert_eq!((space.landing(&c(5, 2)), sel.active()), (Some(c(4, 2)), Some(&c(4, 2))), "{name}");
    }
}

// The lines that a view scrolls to after Shift+arrow: the row and the column of the end that moved. A range of whole rows
// names no column while only its rows change, and a range of whole columns names no row while only its columns change.
#[test]
fn a_range_of_whole_lines_names_the_line_that_moved() {
    let rows = Positions::new(10);
    let space = CellSpace::new(&rows, 8);
    let cases = [
        ("a block", r((2, 2), (3, 3)), CellDirection::Down, (Some(4), Some(3))),
        ("whole rows, down", space.whole_rows(4, 4), CellDirection::Down, (Some(5), None)),
        ("whole rows, across", space.whole_rows(4, 4), CellDirection::Left, (Some(4), Some(6))),
        ("whole columns, across", space.whole_columns(5, 5).unwrap(), CellDirection::Right, (None, Some(6))),
        ("whole columns, up", space.whole_columns(5, 5).unwrap(), CellDirection::Up, (Some(8), Some(5))),
    ];
    for (name, range, direction, lines) in cases {
        let mut sel = CellSelection::range(range);
        let head = sel.head(&space);
        assert!(sel.extend(direction, &space), "{name}");
        assert_eq!(sel.head_lines(head, &space), Some(lines), "{name}");
    }
    let sheet = CellSelection::range(space.all().unwrap());
    assert_eq!(sheet.head_lines(sheet.head(&space), &space), Some((None, None)));
    assert_eq!(CellSelection::default().head_lines(None, &space), None);
}

// The line of a range's end that a view scrolls to is one that shows: the nearest one before a hidden end, and none in a
// range that shows none.
#[test]
fn a_hidden_end_of_a_range_names_the_nearest_line_that_shows() {
    let rows = Positions::new(10);
    let (hidden_rows, hidden_columns) = (|row| (3..=4).contains(&row), |column| column == 6);
    let space = CellSpace::new(&rows, 8).hidden_rows(&hidden_rows).hidden_columns(&hidden_columns);
    for (range, lines) in [
        (r((1, 1), (4, 5)), (Some(2), Some(5))),
        (r((1, 1), (5, 6)), (Some(5), Some(5))),
        (r((3, 1), (4, 6)), (None, Some(5))),
        (r((1, 6), (2, 6)), (Some(2), None)),
    ] {
        let sel = CellSelection::range(range.clone());
        assert_eq!(sel.head_lines(sel.head(&space), &space), Some(lines), "{range:?}");
    }
}

// A merged cell with hidden lines is at its nearest part that shows, and an arrow leaves it from there.
#[test]
fn a_merged_cell_with_hidden_lines_is_at_a_part_that_shows() {
    let rows = Positions::new(8);
    let (hidden_rows, hidden_columns) = (|row| matches!(row, 2 | 5), |column| column == 2);
    let merges = [r((2, 2), (4, 4)), r((5, 0), (5, 1))];
    let space = CellSpace::new(&rows, 8).merges(&merges).hidden_rows(&hidden_rows).hidden_columns(&hidden_columns);
    for (cell, shown) in [(c(2, 2), Some(c(3, 3))), (c(4, 4), Some(c(4, 4))), (c(1, 1), Some(c(1, 1))), (c(2, 1), None), (c(5, 0), None)] {
        assert_eq!(space.shown_part(cell), shown, "{cell:?}");
    }
    for (direction, next) in
        [(CellDirection::Up, c(1, 3)), (CellDirection::Down, c(6, 3)), (CellDirection::Left, c(3, 1)), (CellDirection::Right, c(3, 5))]
    {
        assert_eq!(space.neighbour(c(2, 2), direction), Some(next), "{direction:?}");
    }
}

// A merged cell counts as selected by its first cell: where a range holds only a later part of it, Cmd/Ctrl+click adds
// the merged cell, and the next one takes it out.
#[test]
fn a_toggle_goes_by_the_first_cell_of_a_merged_cell() {
    let rows = Positions::new(4);
    let merges = [r((0, 1), (0, 2))];
    let space = CellSpace::new(&rows, 4).merges(&merges);
    let mut sel = CellSelection::range(space.whole_columns(2, 2).unwrap());
    assert!(sel.toggle(c(0, 2), &space));
    assert_eq!((sel.active(), sel.current(), sel.toggled()), (Some(&c(0, 1)), Some(&merges[0]), [].as_slice()));
    assert!(sel.toggle(c(0, 2), &space));
    assert_eq!(sel.toggled(), [c(0, 1)]);
}

/// Numbers that look random and are the same in every run (xorshift64).
struct Numbers(u64);

impl Numbers {
    /// A number from 0 to `end`, without `end`.
    fn below(&mut self, end: u32) -> u32 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        ((self.0 >> 32) % u64::from(end)) as u32
    }

    /// A cell in the first `rows` rows and `columns` columns.
    fn cell(&mut self, rows: u32, columns: u32) -> CellAt<u32> {
        c(self.below(rows), self.below(columns))
    }

    /// A range there.
    fn range(&mut self, rows: u32, columns: u32) -> CellRange<u32> {
        CellRange::cells(self.cell(rows, columns), self.cell(rows, columns))
    }
}

/// What is wrong with `sel` in the table `space`: a range with no cell, an active cell or an anchor outside the current
/// range, or a cell outside the table.
fn misplaced(sel: &CellSelection<u32>, space: &CellSpace<'_, u32>) -> Option<String> {
    let inside = |cell: &CellAt<u32>| cell.row < space.row_count() && cell.column < space.column_count();
    let empty = |range: &CellRange<u32>| range.columns.is_empty() || range.rows().is_empty();
    if let Some(range) = sel.ranges().iter().find(|range| empty(range) || !inside(&c(*range.rows().end(), *range.column_span().end()))) {
        return Some(format!("the range {range:?}"));
    }
    let current = sel.current()?;
    [sel.active(), sel.anchor_cell()]
        .into_iter()
        .find(|cell| !cell.is_some_and(|cell| inside(cell) && current.contains(*cell)))
        .map(|cell| format!("{cell:?} beside the current range {current:?}"))
}

// Any rule in any table leaves the active cell, the anchor and every range in the table, with the active cell and the
// anchor in the current range, and a selection that loads again. A rule that reports no change made none. The tables have
// merged cells that reach past the edge, hidden lines and locked cells, and their size changes between the rules, with
// and without a `fit`.
#[test]
fn every_rule_keeps_the_selection_in_the_table() {
    let mut numbers = Numbers(0x2545_F491_4F6C_DD1D);
    let mut changes = [0; 12];
    for table in 0..400 {
        let (most_rows, most_columns) = (1 + numbers.below(7), 1 + numbers.below(7));
        let mut merges: Vec<CellRange<u32>> = Vec::new();
        for _ in 0..numbers.below(4) {
            let merge = numbers.range(most_rows + 2, most_columns + 2);
            let apart = |other: &CellRange<u32>| {
                let apart = |a: std::ops::RangeInclusive<u32>, b: std::ops::RangeInclusive<u32>| a.end() < b.start() || b.end() < a.start();
                apart(other.rows(), merge.rows()) || apart(other.column_span(), merge.column_span())
            };
            if merges.iter().all(apart) {
                merges.push(merge);
            }
        }
        // One line in four is hidden, and one cell in five is locked.
        let [hidden_rows, hidden_columns] = [(); 2].map(|()| [(); 7].map(|()| numbers.below(4) == 0));
        let locked: Vec<CellAt<u32>> = (0..10).map(|_| numbers.cell(7, 7)).collect();
        let (hidden_rows, hidden_columns) = (|row: u32| hidden_rows[row as usize], |column: u32| hidden_columns[column as usize]);
        let unlocked = |cell| !locked.contains(&cell);
        let mut sel = CellSelection::default();
        for step in 0..60 {
            let (row_total, columns) = (1 + numbers.below(most_rows), 1 + numbers.below(most_columns));
            let rows = Positions::new(row_total);
            let mut space = CellSpace::new(&rows, columns).merges(&merges).selectable(&unlocked);
            if table % 2 == 0 {
                space = space.hidden_rows(&hidden_rows).hidden_columns(&hidden_columns);
            }
            let (cell, range) = (numbers.cell(row_total + 1, columns + 1), numbers.range(row_total + 1, columns + 1));
            let direction = [CellDirection::Up, CellDirection::Down, CellDirection::Left, CellDirection::Right][numbers.below(4) as usize];
            let (along, back) = ([CellAdvance::Tab, CellAdvance::Enter][numbers.below(2) as usize], numbers.below(2) == 0);
            let before = sel.clone();
            let rule = numbers.below(12);
            let changed = match rule {
                0 => sel.select(cell, &space),
                1 => sel.extend_to(cell, &space),
                2 => sel.add(cell, &space),
                3 | 4 => sel.toggle(cell, &space),
                5 => sel.select_range(range, &space),
                6 => sel.add_range(range, &space),
                7 => sel.extend_current(range, &space),
                8 => sel.extend(direction, &space),
                9 => sel.step(direction, &space),
                10 => sel.advance(along, back, &space),
                _ => sel.fit(&space),
            };
            let case = || format!("rule {rule} in step {step} of table {table}: {before:?} became {sel:?} in {row_total} rows and {columns} columns");
            assert_eq!(changed, sel != before, "{}", case());
            if changed {
                changes[rule as usize] += 1;
                assert_eq!(misplaced(&sel, &space), None, "{}", case());
                assert_eq!(reloaded(&sel), sel, "{}", case());
            }
        }
    }
    assert!(changes.iter().all(|changes| *changes > 100), "each rule changed the selection often: {changes:?}");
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
