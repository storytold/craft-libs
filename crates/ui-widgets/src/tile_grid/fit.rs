//! Fitting equal-aspect pictures into a view.

use egui::{Rect, Vec2};

/// The column count with the largest equal-aspect picture inside `area`, allowing `gap` between cells and
/// `caption` below each picture. The first count wins a tie. At least one column is returned, even for no pictures
/// or a zero cap; otherwise the search ends at `min(count, most)`. An invalid aspect uses 16:9.
pub fn fit_columns(count: usize, area: Rect, aspect: f32, gap: Vec2, caption: f32, most: usize) -> usize {
    let aspect = if aspect.is_finite() && aspect > 0.0 { aspect } else { 16.0 / 9.0 };
    best_columns(count, most, |columns| {
        let rows = count.max(1).div_ceil(columns);
        let width = (area.width() - gap.x * columns.saturating_sub(1) as f32) / columns as f32;
        let height = (area.height() - gap.y * rows.saturating_sub(1) as f32) / rows as f32 - caption;
        width.min(height * aspect).max(0.0)
    })
}

/// Shares candidate ordering and tie handling with arrangers whose groups change the row count.
pub(super) fn best_columns(count: usize, most: usize, mut picture_width: impl FnMut(usize) -> f32) -> usize {
    let mut best = (1, 0.0_f32);
    for columns in 1..=count.max(1).min(most.max(1)) {
        let width = picture_width(columns);
        if width > best.1 {
            best = (columns, width);
        }
    }
    best.0
}
