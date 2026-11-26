//! Fitting equal-aspect pictures into a view.

use egui::{Rect, Vec2};

/// The column count in `1..=min(count, most)` with the largest picture of `aspect` in `area`.
pub fn fit_columns(count: usize, area: Rect, aspect: f32, gap: Vec2, caption: f32, most: usize) -> usize {
    let _ = (count, area, aspect, gap, caption, most);
    todo!("ss.F5")
}
