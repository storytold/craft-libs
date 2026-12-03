//! Page order on physical sheets. Positions index the caller's selected pages in order.
//! Unoccupied cells stay blank. The caller supplies paper dimensions and places each cell.

/// Edge at which the reader opens a folded booklet.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Binding {
    /// The spine is on the left.
    #[default]
    Left,
    /// The spine is on the right.
    Right,
}

/// Left and right page positions on both faces of one folded sheet.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct BookletSheet {
    /// Front, as viewed before folding.
    pub front: [Option<usize>; 2],
    /// Back, as viewed from the other side.
    pub back: [Option<usize>; 2],
}

/// Plan a saddle-stitched booklet from the outer sheet to the center.
/// Padding follows the last selected page. An empty selection produces no sheets.
pub fn booklet_sheets(page_count: usize, binding: Binding) -> impl ExactSizeIterator<Item = BookletSheet> {
    let sheets = page_count.div_ceil(4);
    let pair = move |left, right| {
        let positions = match binding {
            Binding::Left => [left, right],
            Binding::Right => [right, left],
        };
        positions.map(|p| (p < page_count).then_some(p))
    };
    (0..sheets).map(move |sheet| {
        // The last position of the final group of four fits even when its length would overflow.
        let last = (sheets - 1) * 4 + 3;
        let first = 2 * sheet;
        BookletSheet { front: pair(last - first, first), back: pair(first + 1, last - first - 1) }
    })
}

/// Selected-page position in one cell of a single-sided cut-and-stack job.
/// After cutting, stacking the cell piles in order restores the original selection.
/// `sheet` and `cell` start at zero. Empty or out-of-range cells return `None`.
pub fn cut_stack_position(page_count: usize, cells_per_sheet: usize, sheet: usize, cell: usize) -> Option<usize> {
    if cells_per_sheet == 0 {
        return None;
    }
    let sheets = page_count.div_ceil(cells_per_sheet);
    if sheet >= sheets || cell >= cells_per_sheet {
        return None;
    }
    let position = cell.checked_mul(sheets)?.checked_add(sheet)?;
    (position < page_count).then_some(position)
}
