//! `ExtentLayout`: rows of any height in one column, over an `ExtentIndex` the caller keeps.

use crate::columns::ColumnKey;
use crate::extent_index::ExtentIndex;
use crate::item_layout::{ItemLayout, column_cells, column_under};
use crate::nav::NavShape;
use crate::scroll::ScrollPos;
use emath::{Pos2, Rect, Vec2};
use std::collections::BTreeMap;

/// Rows of any height, one below the other: a long list or tree whose owner keeps the heights in an [`ExtentIndex`] and
/// changes them there as rows are measured, come and go. Where `SpanLayout::sized` reads the size of every row each time
/// it is built, this takes a clone of the index, which costs the same for ten rows and for a hundred thousand.
///
/// It places rows as `SpanLayout::sized` does for the same heights, but for a first row of height 0: that one takes no
/// hit at the very top, as no row of height 0 does. The rows of a tree are the shown ones, in order. A row past the last
/// starts at the end of the content and has no height.
#[derive(Clone, Debug)]
pub struct ExtentLayout {
    extents: ExtentIndex,
    width: f32,
    /// The columns with their widths, from the start edge.
    columns: Vec<(ColumnKey, f32)>,
    /// The strip before the first column, outside every column.
    column_lead: f32,
    tree: bool,
    auto: bool,
    /// The rows as wide as they measured (`set_fit`), by position.
    fits: BTreeMap<usize, f32>,
}

impl ExtentLayout {
    /// One row per extent of `extents`, `width` wide, with no columns. The heights are the caller's: the item step
    /// measures no row.
    pub fn new(extents: ExtentIndex, width: f32) -> Self {
        Self { extents, width, columns: Vec::new(), column_lead: 0.0, tree: false, auto: false, fits: BTreeMap::new() }
    }

    /// Rows as tall as they measure themselves: the item step measures the rows it shows and gives their heights to this
    /// layout, and a row it has not measured keeps its extent. The caller's own index does not change.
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

    /// The width of row `at`: the rows', or less where it is as wide as it measured.
    fn width_of(&self, at: usize) -> f32 {
        self.fits.get(&at).map_or(self.width, |fit| fit.min(self.width))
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

    fn visible(&self, offset: ScrollPos, view: Vec2, out: &mut Vec<usize>) {
        out.extend(self.extents.span(offset.y, offset.y + f64::from(view.y)));
    }

    fn rect(&self, at: usize, offset: ScrollPos) -> Rect {
        let top = (self.extents.start(at) - offset.y) as f32;
        Rect::from_min_size(Pos2::new(-(offset.x as f32), top), Vec2::new(self.width_of(at), self.extents.extent(at)))
    }

    fn hit(&self, point: Pos2, offset: ScrollPos) -> Option<usize> {
        let (at, _) = self.extents.at(f64::from(point.y) + offset.y)?;
        // A row as wide as it measured takes no point past its end.
        (!self.fits.contains_key(&at) || f64::from(point.x) + offset.x < f64::from(self.width_of(at))).then_some(at)
    }

    fn nav(&self) -> NavShape {
        if self.tree { NavShape::Tree } else { NavShape::Flat }
    }

    fn cells(&self, at: usize, offset: ScrollPos, out: &mut Vec<(ColumnKey, Rect)>) {
        column_cells(self.rect(at, offset), self.column_lead, &self.columns, out);
    }

    fn set_columns(&mut self, columns: &[(ColumnKey, f32)]) {
        self.columns = columns.to_vec();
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
        match width {
            Some(width) => self.fits.insert(at, width),
            None => self.fits.remove(&at),
        };
    }
}
