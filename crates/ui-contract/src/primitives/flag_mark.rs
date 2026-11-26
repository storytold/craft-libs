//! Flag-mark shapes and the shared painters for flagged text.

use egui::{Color32, Pos2};
use std::ops::Range;

/// The shape of a flag mark, supplied through the app environment.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, crate::runtime::env::EnvValue, crate::contract::MemoProps)]
#[non_exhaustive]
pub enum FlagMark {
    /// A straight segment, the default shape.
    #[default]
    Straight,
    /// A wave with wavelength four times its stroke width and amplitude equal to its stroke width.
    Wave,
}

/// Paints a flag mark as a segment or a wave with wavelength four times `width` and amplitude `width`.
pub fn paint_flag_mark(painter: &egui::Painter, a: Pos2, b: Pos2, mark: FlagMark, ink: Color32, width: f32) {
    let _ = (painter, a, b, mark, ink, width);
    todo!("cv.F2")
}

/// Paints flagged character ranges row by row, rotated by `angle` about `origin`.
pub fn paint_galley_flags(
    painter: &egui::Painter,
    origin: Pos2,
    angle: f32,
    galley: &egui::Galley,
    flags: &[(Range<usize>, Color32)],
    mark: FlagMark,
    width: f32,
) {
    let _ = (painter, origin, angle, galley, flags, mark, width);
    todo!("cv.F3")
}
