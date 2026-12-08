use crate::imposition::{Binding, BookletSheet, booklet_sheets, cut_stack_position};
use craft_ui::testing::trial;

#[trial]
fn booklet_keeps_padding_on_its_own_side_and_mirrors_right_binding() {
    let map = |pages: &[usize], sheet: BookletSheet| [sheet.front, sheet.back].map(|slots| slots.map(|slot| slot.map(|i| pages[i])));
    // A nonconsecutive selection containing a repeated page.
    let pages = [7, 4, 9, 4, 2];
    let left: Vec<_> = booklet_sheets(pages.len(), Binding::Left).map(|s| map(&pages, s)).collect();
    assert_eq!(left, [[[None, Some(7)], [Some(4), None]], [[None, Some(9)], [Some(4), Some(2)]]]);
    let right: Vec<_> = booklet_sheets(pages.len(), Binding::Right).map(|s| map(&pages, s)).collect();
    assert_eq!(right, [[[Some(7), None], [None, Some(4)]], [[Some(9), None], [Some(2), Some(4)]]]);
    assert_eq!(booklet_sheets(0, Binding::Left).len(), 0);
    let first = booklet_sheets(usize::MAX, Binding::Left).next().unwrap();
    assert_eq!(first.front, [None, Some(0)]);
    assert_eq!(first.back, [Some(1), Some(usize::MAX - 1)]);
}

#[trial]
fn cut_stack_restores_reading_order_without_filling_empty_cells() {
    let row = |sheet| [0, 1, 2, 3].map(|cell| cut_stack_position(10, 4, sheet, cell));
    assert_eq!(row(0), [Some(0), Some(3), Some(6), Some(9)]);
    assert_eq!(row(1), [Some(1), Some(4), Some(7), None]);
    assert_eq!(row(2), [Some(2), Some(5), Some(8), None]);
    assert_eq!(row(3), [None; 4]);
    assert_eq!(cut_stack_position(0, 4, 0, 0), None);
    assert_eq!(cut_stack_position(10, 0, 0, 0), None);
    assert_eq!(cut_stack_position(10, 4, 0, 4), None);
    assert_eq!(cut_stack_position(usize::MAX, usize::MAX - 1, 1, usize::MAX - 2), None);
}

#[trial]
fn reading_the_folded_booklet_or_cut_piles_recovers_the_selection() {
    for count in 0..=128 {
        let expected: Vec<_> = (0..count).collect();
        for binding in [Binding::Left, Binding::Right] {
            let sheets: Vec<_> = booklet_sheets(count, binding).collect();
            let (left, right) = if binding == Binding::Left { (0, 1) } else { (1, 0) };
            let first_half = sheets.iter().flat_map(|sheet| [sheet.front[right], sheet.back[left]]);
            let second_half = sheets.iter().rev().flat_map(|sheet| [sheet.back[right], sheet.front[left]]);
            assert_eq!(first_half.chain(second_half).flatten().collect::<Vec<_>>(), expected);
        }
        for cells in [1, 2, 3, 4, 6, 9, 16] {
            let piles = (0..cells).flat_map(|cell| (0..count.div_ceil(cells)).filter_map(move |sheet| cut_stack_position(count, cells, sheet, cell)));
            assert_eq!(piles.collect::<Vec<_>>(), expected);
        }
    }
}
