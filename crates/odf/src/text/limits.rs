/// Largest zip entry we inflate.
pub(super) const MAX_ENTRY: u64 = 256 << 20;

/// Deepest element nesting handled in content.xml.
pub(super) const MAX_XML_DEPTH: usize = 512;

/// Most sections an import makes (page-style changes and column sections); later ones are ignored.
pub(super) const MAX_SECTIONS: usize = 10_000;

/// Longest shown text a field keeps, in bytes.
pub(super) const MAX_FIELD_RESULT: usize = 64 << 10;

/// Most comments read; later ones are left out.
pub(super) const MAX_COMMENTS: usize = 100_000;

/// Most `text:changed-region`s read (hostile input).
pub(super) const MAX_REGIONS: usize = 10_000;

/// Most insertions open at once (`text:change-start` without its end yet).
pub(super) const MAX_OPEN_INSERTIONS: usize = 64;

/// Longest change author or date kept, in characters.
pub(super) const MAX_INFO_CHARS: usize = 256;
/// Most spaces the document's `text:s` elements add beyond the one each stands for (hostile input).
pub(super) const MAX_EXTRA_SPACES: usize = 4 << 20;

/// Most weight the extra copies of the document's repeated table rows and cells may add up to
/// (hostile input: a repeated row holding a repeated cell, nested, would build millions of cells
/// from a few bytes). A cell, a paragraph and an inline each weigh one, and owned text weighs one
/// per [`REPEAT_TEXT_BYTES`] bytes (a repeated footnote or text box included). Once it is spent,
/// a repeated row or cell is kept once.
pub(super) const MAX_REPEAT_WEIGHT: usize = 256 << 10;

/// Most cells the extra copies of the document's repeated table rows and cells may add up to
/// (hostile input: a tiny file would otherwise build millions of cells). Every copied cell counts,
/// those inside nested tables and covered cells too; headers, footers and the body share it.
/// Once it is spent, a repeated row or cell is kept once.
pub(super) const MAX_REPEAT_CELLS: usize = 64 << 10;

/// Bytes of owned text that add one to the repeat weight.
pub(super) const REPEAT_TEXT_BYTES: usize = 32;

/// What is left of the document's repeat budgets: see [`MAX_REPEAT_WEIGHT`] and
/// [`MAX_REPEAT_CELLS`]. The headers and footers share one with the body read after them.
#[derive(Clone, Copy, Debug)]
pub(super) struct RepeatBudget {
    pub(super) weight: usize,
    pub(super) cells: usize,
}

impl RepeatBudget {
    pub(super) const fn full() -> Self {
        Self { weight: MAX_REPEAT_WEIGHT, cells: MAX_REPEAT_CELLS }
    }
}
