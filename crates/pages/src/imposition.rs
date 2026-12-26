//! Page order on physical sheets. Positions index the caller's selected pages in order.
//! Unoccupied cells stay blank. The caller supplies paper dimensions and places each cell.

use std::collections::HashSet;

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

/// The most selected pages [`impose`] takes.
pub const MAX_IMPOSED_PAGES: usize = crate::print_range::MAX_SELECTED;

/// The most pages in one signature of [`Style::PerfectBound`].
pub const MAX_SIGNATURE_SIZE: usize = 1024;

/// How pages are arranged on printer spreads.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub enum Style {
    /// Two pages per spread. All sheets nest into one signature, folded and stitched at the spine.
    #[default]
    SaddleStitch,
    /// Two pages per spread, in signatures of the size [`Params`] gives, folded separately and bound
    /// one after another.
    PerfectBound,
    /// Two consecutive pages per spread, printed on one side.
    TwoUpConsecutive,
    /// Three consecutive pages per spread, printed on one side.
    ThreeUpConsecutive,
    /// Four consecutive pages per spread, printed on one side.
    FourUpConsecutive,
}

impl Style {
    /// The number of cells side by side on each spread.
    pub const fn pages_per_spread(self) -> usize {
        match self {
            Self::SaddleStitch | Self::PerfectBound | Self::TwoUpConsecutive => 2,
            Self::ThreeUpConsecutive => 3,
            Self::FourUpConsecutive => 4,
        }
    }
}

/// What [`impose`] arranges pages by.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct Params {
    /// The arrangement.
    pub style: Style,
    /// The edge the reader opens the result at. [`Binding::Right`] lists the cells of every spread
    /// in the reverse of their order with [`Binding::Left`].
    pub binding: Binding,
    /// Pages per signature, a multiple of 4 from 4 to [`MAX_SIGNATURE_SIZE`]. Only
    /// [`Style::PerfectBound`] reads it.
    pub signature_size: usize,
}

impl Params {
    /// Bound on the left, with 16 pages per signature.
    pub const fn new(style: Style) -> Self {
        Self { style, binding: Binding::Left, signature_size: 16 }
    }

    /// The edge the reader opens the result at.
    #[must_use]
    pub const fn binding(mut self, binding: Binding) -> Self {
        self.binding = binding;
        self
    }

    /// Pages per signature of [`Style::PerfectBound`].
    #[must_use]
    pub const fn signature_size(mut self, pages: usize) -> Self {
        self.signature_size = pages;
        self
    }
}

/// A side of a folded sheet.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Face {
    /// The side that holds the sheet's first page.
    Front,
    /// The other side.
    Back,
}

/// One printed side: a row of cells, each holding a page or left blank.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct Spread {
    /// The signature the spread belongs to, from zero. Zero in the consecutive styles.
    pub signature: usize,
    /// The sheet within its signature, from zero at the outermost. Zero in the consecutive styles.
    pub sheet: usize,
    /// The side of the sheet; `None` in the consecutive styles, which have no folded sheets.
    pub face: Option<Face>,
    /// Positions in the selection from left to right; `None` is a blank cell.
    pub cells: Vec<Option<usize>>,
}

/// Why pages cannot be imposed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum ImposeError {
    /// Nothing is selected.
    NoPages,
    /// More than [`MAX_IMPOSED_PAGES`] pages are selected.
    TooManyPages,
    /// The signature size isn't a multiple of 4 from 4 to [`MAX_SIGNATURE_SIZE`].
    SignatureSize,
    /// The creep is not a finite number.
    Creep,
    /// The signature has no sheet with this index.
    Sheet,
}

impl std::fmt::Display for ImposeError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::NoPages => f.write_str("there are no pages to impose"),
            Self::TooManyPages => write!(f, "at most {MAX_IMPOSED_PAGES} pages can be imposed at once"),
            Self::SignatureSize => write!(f, "the signature size must be a multiple of 4 from 4 to {MAX_SIGNATURE_SIZE}"),
            Self::Creep => f.write_str("the creep must be a finite number"),
            Self::Sheet => f.write_str("the signature has no such sheet"),
        }
    }
}

impl std::error::Error for ImposeError {}

/// Arrange `selected` pages on printer spreads, in printing order. In the folded styles each sheet
/// gives its front and then its back, from the outermost sheet of the first signature.
///
/// The last signature or row is filled with blank cells: saddle stitch to a multiple of 4 pages,
/// perfect bound to the whole signature size, the consecutive styles to a full spread.
pub fn impose(selected: usize, params: &Params) -> Result<Vec<Spread>, ImposeError> {
    if selected == 0 {
        return Err(ImposeError::NoPages);
    }
    if selected > MAX_IMPOSED_PAGES {
        return Err(ImposeError::TooManyPages);
    }
    let signature_size = match params.style {
        Style::SaddleStitch => selected.next_multiple_of(4),
        Style::PerfectBound => {
            let size = params.signature_size;
            if size == 0 || size > MAX_SIGNATURE_SIZE || !size.is_multiple_of(4) {
                return Err(ImposeError::SignatureSize);
            }
            size
        }
        Style::TwoUpConsecutive | Style::ThreeUpConsecutive | Style::FourUpConsecutive => return Ok(consecutive(selected, params)),
    };
    let signatures = (0..selected).step_by(signature_size).enumerate();
    Ok(signatures.flat_map(|(signature, first)| fold_signature(selected, first, signature_size, params.binding, signature)).collect())
}

/// The spreads of the signature whose first page is at `first`.
fn fold_signature(selected: usize, first: usize, size: usize, binding: Binding, signature: usize) -> impl Iterator<Item = Spread> {
    booklet_sheets(size, binding).enumerate().flat_map(move |(sheet, faces)| {
        [(Face::Front, faces.front), (Face::Back, faces.back)].map(|(face, slots)| {
            let cells = slots.map(|slot| slot.map(|p| first + p).filter(|p| *p < selected)).to_vec();
            Spread { signature, sheet, face: Some(face), cells }
        })
    })
}

fn consecutive(selected: usize, params: &Params) -> Vec<Spread> {
    let across = params.style.pages_per_spread();
    let row = |first: usize| {
        let mut cells: Vec<_> = (first..first + across).map(|p| (p < selected).then_some(p)).collect();
        if params.binding == Binding::Right {
            cells.reverse();
        }
        Spread { signature: 0, sheet: 0, face: None, cells }
    };
    (0..selected).step_by(across).map(row).collect()
}

/// Remove the folded sheets that hold no page on either face. A sheet with a page on one face keeps
/// both, so two-sided printing stays in step. Spreads without a face always stay. Takes the spreads
/// of one [`impose`] call: a second imposition numbers its signatures from zero again.
pub fn drop_blank_sheets(mut spreads: Vec<Spread>) -> Vec<Spread> {
    let used: HashSet<_> = spreads.iter().filter(|s| s.cells.iter().any(Option::is_some)).map(|s| (s.signature, s.sheet)).collect();
    spreads.retain(|s| s.face.is_none() || used.contains(&(s.signature, s.sheet)));
    spreads
}

/// How far the pages on both faces of a folded sheet move toward the spine to make up for the
/// thickness of the paper, in the unit of `creep`. Negative results move away from the spine: add
/// the result to the left cell's x and subtract it from the right cell's.
///
/// `sheets` is the number of sheets in the signature, including any that [`drop_blank_sheets`]
/// removed, and `sheet` counts from zero at the outermost. Between the outermost and the innermost
/// sheet, the gap between facing pages changes by `|creep|` in equal steps. A negative `creep`
/// leaves the outermost sheet in place and moves the inner ones toward the spine; a positive one
/// leaves the innermost in place and moves the outer ones away. A signature of one sheet never moves.
pub fn creep_shift(creep: f64, sheets: usize, sheet: usize) -> Result<f64, ImposeError> {
    if !creep.is_finite() {
        return Err(ImposeError::Creep);
    }
    if sheet >= sheets {
        return Err(ImposeError::Sheet);
    }
    let steps = if creep < 0.0 { sheet } else { sheets - 1 - sheet };
    // Also covers a signature of one sheet, and keeps a sheet that stays from getting a negative zero.
    if steps == 0 || creep == 0.0 {
        return Ok(0.0);
    }
    Ok(-creep / 2.0 * (steps as f64 / (sheets - 1) as f64))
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
