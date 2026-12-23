//! Identity Hald charts: every colour of a 3D LUT's grid as the pixels of one square image.
//!
//! Grade the chart in another app, and [`read_chart`] turns the result into a [`LutFile`].
//!
//! A chart of `level` L holds the L²-point grid of a 3D LUT in an image with sides of L³ pixels:
//! level 8 is a 64³ grid in 512 × 512 pixels. The colours run along the rows from the top left,
//! red fastest, then green, then blue, as in FFmpeg's `haldclutsrc`.
//!
//! The samples are plain RGB code values, and nothing here converts them: the image the chart is
//! saved in and the one read back must be in the same colour encoding. A resize or a lossy format
//! spoils the chart, which its size can't show. There is no alpha: drop the channel of an RGBA
//! image, which must be opaque, before [`read_chart`].
//!
//! An ungraded chart reads back as the identity to within half a code value: 1/510 for `u8`,
//! 1/131070 for `u16`, and exactly for `f32`.

use crate::lutfile::{LutError, LutFile, MAX_SIZE, err};

/// The levels a chart can have, up to the largest grid a [`LutFile`] holds (121³ for level 11).
pub const LEVELS: std::ops::RangeInclusive<usize> = 2..=MAX_SIZE.isqrt();

mod sealed {
    pub trait Sealed {}
    impl Sealed for u8 {}
    impl Sealed for u16 {}
    impl Sealed for f32 {}
}

/// A sample of a chart's pixels: `u8`, `u16` (both full range) or `f32` (0 to 1).
pub trait Sample: Copy + sealed::Sealed {
    fn from_unit(v: f32) -> Self;
    fn to_unit(self) -> f32;
}

impl Sample for u8 {
    fn from_unit(v: f32) -> u8 {
        (v * 255.0).round() as u8
    }
    fn to_unit(self) -> f32 {
        f32::from(self) / 255.0
    }
}

impl Sample for u16 {
    fn from_unit(v: f32) -> u16 {
        (v * 65535.0).round() as u16
    }
    fn to_unit(self) -> f32 {
        f32::from(self) / 65535.0
    }
}

impl Sample for f32 {
    fn from_unit(v: f32) -> f32 {
        v
    }
    fn to_unit(self) -> f32 {
        self
    }
}

/// The width and height in pixels of the chart of `level`, one of [`LEVELS`].
pub fn chart_side(level: usize) -> Result<usize, LutError> {
    if LEVELS.contains(&level) { Ok(level.pow(3)) } else { err(format!("Hald chart level {level} ({} to {})", LEVELS.start(), LEVELS.end())) }
}

/// The RGB samples of the identity chart of `level`, [`chart_side`] pixels wide and high.
/// Integer samples are rounded to the nearest.
pub fn identity_chart<S: Sample>(level: usize) -> Result<Vec<S>, LutError> {
    chart_side(level)?;
    let grid = LutFile::identity(level * level)?;
    Ok(grid.data.into_iter().map(S::from_unit).collect())
}

/// The LUT of a graded chart, given as RGB samples from the top left, without row padding.
///
/// Float samples outside 0 to 1 are clamped. A size that isn't a chart's, a sample count that
/// doesn't match it and samples that aren't finite are errors.
pub fn read_chart<S: Sample>(title: &str, width: usize, height: usize, rgb: &[S]) -> Result<LutFile, LutError> {
    let level = level_of(width, height)?;
    let expected = width * height * 3;
    if rgb.len() != expected {
        return err(format!("a {width} × {height} Hald chart has {expected} RGB samples, not {}", rgb.len()));
    }
    if rgb.iter().any(|v| !v.to_unit().is_finite()) {
        return err("the Hald chart has a sample that isn't a number");
    }
    let data = rgb.iter().map(|v| v.to_unit().clamp(0.0, 1.0)).collect();
    Ok(LutFile { title: title.to_string(), size: level * level, data, domain_min: [0.0; 3], domain_max: [1.0; 3] })
}

fn level_of(width: usize, height: usize) -> Result<usize, LutError> {
    match LEVELS.into_iter().find(|level| level.pow(3) == width) {
        Some(level) if width == height => Ok(level),
        _ => err(format!("a {width} × {height} image is not a Hald chart, which is square with sides of 8, 27, 64 … 1331 pixels")),
    }
}
