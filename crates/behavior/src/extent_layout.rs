//! `ExtentLayout`: rows of any height in one column, over an `ExtentIndex` the caller keeps.

use crate::columns::ColumnKey;
use crate::extent_index::{ExtentIndex, MAX_EXTENT};
use crate::item_layout::{ItemLayout, column_cells, column_under};
use crate::nav::NavShape;
use crate::scroll::ScrollPos;
use emath::{Pos2, Rect, Vec2};
use std::sync::Arc;

/// Rows of any height, one below the other: a long list or tree whose owner keeps the heights in an [`ExtentIndex`] and
/// changes them there as rows are measured, come and go. Where `SpanLayout::sized` reads the size of every row each time
/// it is built, this takes a clone of the index, which costs the same for ten rows and for a hundred thousand, as does a
/// clone of the layout.
///
/// It places rows as `SpanLayout::sized` does for the same heights, but for a first row of height 0: that one takes no
/// hit at the very top, as no row of height 0 does. The rows of a tree are the shown ones, in order. A row past the last
/// starts at the end of the content and has no height.
#[derive(Clone, Debug)]
pub struct ExtentLayout {
    extents: ExtentIndex,
    width: f32,
    /// The columns with their widths, from the start edge.
    columns: Arc<[(ColumnKey, f32)]>,
    /// The strip before the first column, outside every column.
    column_lead: f32,
    tree: bool,
    auto: bool,
    /// The width of each row up to the last that is as wide as it measured (`set_fit`), `NO_FIT` for the others: an index
    /// for its cheap clone, not for its sums.
    fits: ExtentIndex,
    /// The rows that take a hit, ascending; all without this.
    built: Option<Arc<[usize]>>,
}

/// The entry of a row as wide as the rows are, above every width: the greatest extent an index keeps.
const NO_FIT: f32 = MAX_EXTENT;

impl ExtentLayout {
    /// One row per extent of `extents`, `width` wide, with no columns. The heights are the caller's, who measures the rows
    /// and keeps them in the index: the item step measures no row and gives this layout no height.
    ///
    /// The index must have as many rows as the collection's source. With more, the collection asks the source for rows it
    /// does not have; with fewer, the last rows of the source never show.
    pub fn new(extents: ExtentIndex, width: f32) -> Self {
        Self { extents, width, columns: Arc::new([]), column_lead: 0.0, tree: false, auto: false, fits: ExtentIndex::default(), built: None }
    }

    /// Rows as tall as they measure themselves, for a caller that keeps no heights of its own: the item step measures the
    /// rows it shows and gives their heights to this layout, and a row not measured at this width keeps its extent. The
    /// caller's index does not change. The extent of an unmeasured row must be above 0, a guess at its height: a row of 0
    /// is not in view, so it would never be measured.
    #[must_use]
    pub fn auto_rows(mut self) -> Self {
        self.auto = true;
        self
    }

    /// The columns with their widths, from the start edge.
    #[must_use]
    pub fn columns(mut self, columns: Vec<(ColumnKey, f32)>) -> Self {
        ItemLayout::set_columns(&mut self, &columns);
        self
    }

    /// Rows that expand and collapse.
    #[must_use]
    pub fn tree(mut self) -> Self {
        self.tree = true;
        self
    }

    /// The heights of the rows, with those the item step measured.
    pub fn extents(&self) -> &ExtentIndex {
        &self.extents
    }

    /// The width row `at` measured, where it is as wide as that.
    fn fit(&self, at: usize) -> Option<f32> {
        (at < self.fits.len()).then(|| self.fits.extent(at)).filter(|&fit| fit < NO_FIT)
    }

    /// The width of row `at`: the rows', or less where it is as wide as it measured.
    fn width_of(&self, at: usize) -> f32 {
        self.fit(at).map_or(self.width, |fit| fit.min(self.width))
    }

    /// Rows are as wide as their columns where those together are wider than the rows.
    fn widen_to_columns(&mut self) {
        self.width = self.width.max(self.column_lead + self.columns.iter().map(|(_, width)| width).sum::<f32>());
    }
}

impl ItemLayout for ExtentLayout {
    fn content_size(&self) -> ScrollPos {
        ScrollPos { x: f64::from(self.width), y: self.extents.total() }
    }

    fn of_extents(extents: &ExtentIndex, width: f32, built: &[usize]) -> Option<Self> {
        Some(ExtentLayout { built: Some(built.into()), ..ExtentLayout::new(extents.clone(), width) })
    }

    fn visible(&self, offset: ScrollPos, view: Vec2, out: &mut Vec<usize>) {
        out.extend(self.extents.span(offset.y, offset.y + f64::from(view.y)));
    }

    fn rect(&self, at: usize, offset: ScrollPos) -> Rect {
        let top = (self.extents.start(at) - offset.y) as f32;
        Rect::from_min_size(Pos2::new(-(offset.x as f32), top), Vec2::new(self.width_of(at), self.extents.extent(at)))
    }

    fn hit(&self, point: Pos2, offset: ScrollPos) -> Option<usize> {
        let (at, _) = self.extents.at(f64::from(point.y) + offset.y)?;
        if self.built.as_ref().is_some_and(|built| built.binary_search(&at).is_err()) {
            return None;
        }
        // A row as wide as it measured takes no point past its end.
        self.fit(at).is_none_or(|fit| f64::from(point.x) + offset.x < f64::from(fit.min(self.width))).then_some(at)
    }

    fn nav(&self) -> NavShape {
        if self.tree { NavShape::Tree } else { NavShape::Flat }
    }

    fn cells(&self, at: usize, offset: ScrollPos, out: &mut Vec<(ColumnKey, Rect)>) {
        column_cells(self.rect(at, offset), self.column_lead, &self.columns, out);
    }

    fn set_columns(&mut self, columns: &[(ColumnKey, f32)]) {
        self.columns = columns.into();
        self.widen_to_columns();
    }

    fn set_column_lead(&mut self, lead: f32) {
        self.column_lead = lead.max(0.0);
        self.widen_to_columns();
    }

    fn column_count(&self) -> usize {
        self.columns.len()
    }

    fn column_key(&self, index: usize) -> Option<ColumnKey> {
        self.columns.get(index).map(|(key, _)| key.clone())
    }

    fn column_at(&self, point: Pos2, offset: ScrollPos) -> Option<usize> {
        column_under(self.columns.iter().map(|(_, width)| *width), f64::from(point.x) + offset.x - f64::from(self.column_lead))
    }

    fn is_auto(&self, at: usize) -> bool {
        self.auto && at < self.extents.len()
    }

    /// The width, for rows that measure themselves: a height measured at another width says nothing about this one, so it
    /// must not replace the row's extent after a resize.
    fn height_cache_key(&self) -> Option<u64> {
        self.auto.then(|| u64::from(self.width.to_bits()))
    }

    fn measured(&mut self, heights: &dyn Fn(usize) -> Option<f32>) {
        if self.auto {
            for at in 0..self.extents.len() {
                if let Some(height) = heights(at) {
                    self.extents.set(at, height);
                }
            }
        }
    }

    /// A row without a measured height keeps its extent.
    fn measured_indexed(&mut self, heights: &mut dyn FnMut() -> Vec<(usize, f32)>) -> bool {
        if self.auto {
            for (at, height) in heights() {
                self.extents.set(at, height);
            }
        }
        self.auto
    }

    fn set_height(&mut self, at: usize, height: f32) {
        if self.auto {
            self.extents.set(at, height);
        }
    }

    fn set_fit(&mut self, at: usize, width: Option<f32>) {
        let known = self.fits.len();
        if at < known {
            self.fits.set(at, width.unwrap_or(NO_FIT));
        } else if let Some(width) = width
            && at < self.extents.len()
        {
            self.fits.insert(known, std::iter::repeat_n(NO_FIT, at - known).chain([width]));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_layout_kept_from_the_last_pass_costs_no_copy_of_its_rows_or_their_widths() {
        const ROWS: usize = 100_000;
        let mut old = ExtentLayout::new(ExtentIndex::new(std::iter::repeat_n(20.0, ROWS)), 100.0).columns(vec![(ColumnKey::index(0), 40.0)]);
        (0..ROWS).for_each(|at| old.set_fit(at, Some(50.0)));
        let mut new = old.clone().auto_rows();
        new.set_fit(ROWS / 3, Some(70.0));
        new.set_height(ROWS / 3, 30.0);
        let written = new.fits.written_since(&old.fits) + new.extents.written_since(&old.extents);
        assert!(written > 0 && written < ROWS / 50, "wrote {written} entries");
        assert!(Arc::ptr_eq(&new.columns, &old.columns), "the columns are shared");
        let width = |layout: &ExtentLayout| layout.rect(ROWS / 3, ScrollPos::default()).width();
        assert!(width(&new) > width(&old), "the kept layout stays as it was");
    }
}
