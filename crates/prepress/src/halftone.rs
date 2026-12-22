//! Halftone screens: an 8-bit plate turned into dots that are either inked or not, for a device
//! that prints the plate as it is.
//!
//! A [`Screen`] lays square cells of one [`DotShape`] over the page, turned by the screen angle.
//! Every pixel has a threshold from its place in its cell, 0 at the cell's centre and 1 at the
//! last point to fill, and is inked when the threshold is below its tint's cut-off. The place is
//! counted from the page's top left, so a page screened in bands has no seams.
//!
//! The cut-off is the threshold below which exactly the tint's share of an ideal cell lies. It
//! isn't the tint itself, because the thresholds of the round and elliptical dots are not evenly
//! spread over the cell: cutting them at 0.4 would ink 34% of it. The cut-offs rise with the tint,
//! so a darker tint keeps every pixel a lighter one inks.
//!
//! A cell has few pixels, and where cells line up with the pixel grid (a multiple of 90° and a
//! whole number of pixels per cell) they would all ink the same ones, rounding a tint to the
//! levels one cell can show. So each cell is moved by up to half a pixel along and across the
//! screen angle, by amounts that depend only on its place in the screen, and a tint comes out
//! right averaged over many cells. A patch a few dozen cells wide can still be a few points of
//! ink off when its cells line up.

use std::f64::consts::TAU;
use std::sync::LazyLock;

use crate::coverage::filled;
use crate::{Band, InkId};

/// The most cells per pixel: two pixels per cell, with room for a resolution rounded to `f32`.
const MAX_CELLS_PER_PIXEL: f64 = 0.5 * (1.0 + 1e-6);

/// The shape of a halftone dot.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum DotShape {
    /// A round dot, turning into a round hole past 50%.
    #[default]
    Round,
    /// An oval dot, longer along the screen angle.
    Ellipse,
    /// Lines along the screen angle, thicker for darker tints.
    Line,
    /// A square with its sides along the screen's axes.
    Square,
    /// A square standing on its corner.
    Diamond,
}

/// The golden ratio's fractional part: its multiples by whole numbers spread evenly between whole
/// numbers.
const GOLDEN: f64 = 0.618_033_988_749_894_9;

/// How much of an elliptical dot's threshold comes from the direction along the screen angle.
const ELLIPSE_ALONG: f64 = 0.35;

static ROUND_CUTS: LazyLock<[f64; 256]> = LazyLock::new(|| cosine_cuts(0.5));
static ELLIPSE_CUTS: LazyLock<[f64; 256]> = LazyLock::new(|| cosine_cuts(ELLIPSE_ALONG));
/// The cut-offs of the shapes whose thresholds are evenly spread over the cell.
static EVEN_CUTS: LazyLock<[f64; 256]> = LazyLock::new(|| std::array::from_fn(|tint| tint as f64 / 255.0));

impl DotShape {
    /// The threshold at (`u`, `v`), in cells along and across the screen angle; cells meet at
    /// whole numbers.
    fn threshold(self, u: f64, v: f64) -> f64 {
        // From 0 at the cell's centre to 1 at its edges.
        let (x, y) = (1.0 - 2.0 * to_whole(u), 1.0 - 2.0 * to_whole(v));
        match self {
            Self::Round => cosine_threshold(0.5, u, v),
            Self::Ellipse => cosine_threshold(ELLIPSE_ALONG, u, v),
            Self::Line => y,
            Self::Square => x.max(y) * x.max(y),
            Self::Diamond if x + y <= 1.0 => (x + y) * (x + y) / 2.0,
            Self::Diamond => 1.0 - (2.0 - x - y) * (2.0 - x - y) / 2.0,
        }
    }

    /// The cut-off of each tint byte, rising from 0 to 1.
    fn cuts(self) -> &'static [f64; 256] {
        match self {
            Self::Round => &ROUND_CUTS,
            Self::Ellipse => &ELLIPSE_CUTS,
            Self::Line | Self::Square | Self::Diamond => &EVEN_CUTS,
        }
    }
}

/// The threshold of the round (`along` 0.5) and elliptical dots.
fn cosine_threshold(along: f64, u: f64, v: f64) -> f64 {
    0.5 + 0.5 * (along * cos_turns(u) + (1.0 - along) * cos_turns(v))
}

/// The distance from `v` to the nearest whole number, `0.0..=0.5`.
fn to_whole(v: f64) -> f64 {
    (v - v.round()).abs()
}

/// `v`, in cells, moved by up to half of `pixel`, the size of a pixel in cells, by an amount that
/// is the same all through a cell.
fn shifted(v: f64, pixel: f64) -> f64 {
    let cell = v.floor();
    // Squared, because multiples of the cell's number itself fall into step with some cell sizes.
    let spread = cell * cell * GOLDEN;
    v + (spread - spread.floor() - 0.5) * pixel
}

/// The cosine of an angle in full turns. Only exact IEEE operations, unlike `f64::cos`, so a
/// screen is the same on every platform; within 1e-11 of the cosine.
fn cos_turns(turns: f64) -> f64 {
    // The sine of `z`, -π/2 to π/2, as its Taylor series up to z^15.
    let z = (0.25 - to_whole(turns)) * TAU;
    let square = z * z;
    let mut sum = 1.0;
    for divisor in [210.0, 156.0, 110.0, 72.0, 42.0, 20.0, 6.0] {
        sum = 1.0 - square / divisor * sum;
    }
    z * sum
}

/// The cut-offs for [`cosine_threshold`]: for each tint byte, the threshold below which that share
/// of the cell lies.
fn cosine_cuts(along: f64) -> [f64; 256] {
    /// Columns a quarter of the cell is summed over.
    const COLUMNS: usize = 128;
    let cosine = |column: f64| cos_turns(column / (2 * COLUMNS) as f64);
    let edges: Vec<f64> = (0..=COLUMNS).map(|i| cosine(i as f64)).collect();
    let middles: Vec<f64> = (0..COLUMNS).map(|i| cosine(i as f64 + 0.5)).collect();
    // Along a column the threshold passes `cut` where the cosine across it passes one value.
    let share = |cut: f64| middles.iter().map(|c| above(&edges, (1.0 - 2.0 * cut - along * c) / (1.0 - along))).sum::<f64>() / COLUMNS as f64;
    std::array::from_fn(|tint| match tint {
        0 => 0.0,
        255 => 1.0,
        _ => {
            let (mut low, mut high) = (0.0, 1.0);
            for _ in 0..30 {
                let middle = f64::midpoint(low, high);
                if share(middle) < tint as f64 / 255.0 { low = middle } else { high = middle }
            }
            f64::midpoint(low, high)
        }
    })
}

/// How much of the falling curve through `edges`, evenly spaced points, is above `value`: 0 to 1.
fn above(edges: &[f64], value: f64) -> f64 {
    let count = edges.partition_point(|edge| *edge > value);
    match (count.checked_sub(1).and_then(|last| edges.get(last)), edges.get(count)) {
        (None, _) => 0.0,
        (_, None) => 1.0,
        (Some(over), Some(under)) => ((count - 1) as f64 + (over - value) / (over - under)) / (edges.len() - 1) as f64,
    }
}

/// Why a plate can't be screened.
#[derive(Clone, Debug, PartialEq, thiserror::Error)]
#[non_exhaustive]
pub enum ScreenError {
    /// The resolution is zero, negative, infinite or NaN.
    #[error("the resolution must be positive and finite, not {0} dpi")]
    Resolution(f32),
    /// The frequency is zero, negative, infinite or NaN.
    #[error("the screen frequency must be positive and finite, not {0} lpi")]
    Frequency(f64),
    /// The cells would be smaller than two pixels.
    #[error("a screen frequency of {frequency} lpi is too high for {dpi} dpi")]
    TooFine { frequency: f64, dpi: f32 },
    /// The angle is infinite or NaN.
    #[error("the screen angle must be finite, not {0} degrees")]
    Angle(f64),
    /// The band has no plate for the ink.
    #[error("the band has no plate for this ink")]
    NoPlate,
    /// The plate is empty, or doesn't hold a byte for each of the band's pixels.
    #[error("the plate's size is not the band's width and height")]
    PlateSize,
    /// The screened band can't be allocated.
    #[error("not enough memory for the screened band")]
    Memory,
}

/// A halftone screen for one ink's plate.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Screen {
    /// The step in cells one pixel to the right makes along the screen angle.
    cos: f64,
    /// The step in cells one pixel down makes along the screen angle.
    sin: f64,
    /// The size of a pixel in cells.
    pixel: f64,
    shape: DotShape,
}

impl Screen {
    /// A screen of round dots for plates at `dpi` ([`Plates::dpi`](crate::Plates::dpi), the
    /// resolution they rendered at): `frequency` cells per inch, at most half of `dpi`, turned
    /// clockwise on the page by `angle` degrees.
    ///
    /// One cell of `n` pixels a side shows about `n²` steps between paper and solid.
    pub fn new(dpi: f32, frequency: f64, angle: f64) -> Result<Self, ScreenError> {
        if !dpi.is_finite() || dpi <= 0.0 {
            return Err(ScreenError::Resolution(dpi));
        }
        if !frequency.is_finite() || frequency <= 0.0 {
            return Err(ScreenError::Frequency(frequency));
        }
        if !angle.is_finite() {
            return Err(ScreenError::Angle(angle));
        }
        let pixel = frequency / f64::from(dpi);
        if pixel > MAX_CELLS_PER_PIXEL {
            return Err(ScreenError::TooFine { frequency, dpi });
        }
        let turns = angle.rem_euclid(360.0) / 360.0;
        Ok(Self { cos: cos_turns(turns) * pixel, sin: cos_turns(turns - 0.25) * pixel, pixel, shape: DotShape::default() })
    }

    /// The same screen with dots of `shape`.
    pub fn with_shape(self, shape: DotShape) -> Self {
        Self { shape, ..self }
    }

    /// Screens `ink`'s plate of `band`. Bands of one page join without a seam; for
    /// [`plates`](crate::plates())' whole page, make a band with `top` 0. A tint of 0 inks nothing
    /// and a tint of 255 every pixel. Never panics.
    pub fn band(&self, band: &Band, ink: InkId) -> Result<Screened, ScreenError> {
        let plates = &band.plates;
        let plane = plates.plane(ink).ok_or(ScreenError::NoPlate)?;
        if plane.is_empty() || plates.pixels() != Some(plane.len()) {
            return Err(ScreenError::PlateSize);
        }
        let width = usize::try_from(plates.width).map_err(|_| ScreenError::PlateSize)?;
        let row_bytes = width.div_ceil(8);
        // At most a byte per pixel, so no larger than the plane.
        let mut bits = filled(row_bytes * (plane.len() / width), 0_u8).ok_or(ScreenError::Memory)?;
        let cuts = self.shape.cuts();
        for (row, (tints, out)) in plane.chunks_exact(width).zip(bits.chunks_exact_mut(row_bytes)).enumerate() {
            let y = f64::from(band.top) + row as f64;
            for (column, (eight, byte)) in tints.chunks(8).zip(out).enumerate() {
                for (bit, tint) in eight.iter().enumerate() {
                    if self.inks(*tint, cuts, (column * 8 + bit) as f64, y) {
                        *byte |= 0x80_u8 >> bit;
                    }
                }
            }
        }
        Ok(Screened { top: band.top, width: plates.width, height: plates.height, row_bytes, bits })
    }

    /// Whether a pixel of `tint` at (`x`, `y`) on the page is inked.
    fn inks(&self, tint: u8, cuts: &[f64; 256], x: f64, y: f64) -> bool {
        match tint {
            0 => false,
            255 => true,
            _ => {
                let (u, v) = (x * self.cos + y * self.sin, y * self.cos - x * self.sin);
                self.shape.threshold(shifted(u, self.pixel), shifted(v, self.pixel)) < cuts[usize::from(tint)]
            }
        }
    }
}

/// A screened band of one plate, from [`Screen::band`].
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct Screened {
    /// The band's first row on the page, from the top.
    pub top: u32,
    /// Width in pixels.
    pub width: u32,
    /// Height in pixels.
    pub height: u32,
    /// Bytes per row: `width` bits, padded to a whole byte.
    pub row_bytes: usize,
    /// One bit per pixel, 1 where the pixel is inked: rows from the top, the leftmost pixel in
    /// the highest bit, padding bits 0.
    pub bits: Vec<u8>,
}

impl Screened {
    /// The band as a plate plane, a byte per pixel as in [`Plates::planes`](crate::Plates::planes):
    /// 255 where the pixel is inked, else 0. Empty when it can't be allocated.
    pub fn tints(&self) -> Vec<u8> {
        let (width, height) = (self.width as usize, self.height as usize);
        let mut tints = Vec::new();
        if tints.try_reserve_exact(width.saturating_mul(height)).is_err() {
            return tints;
        }
        for row in self.bits.chunks_exact(self.row_bytes.max(1)).take(height) {
            let pixels = row.iter().flat_map(|byte| (0..8).map(move |bit| if byte & (0x80_u8 >> bit) == 0 { 0_u8 } else { 255 }));
            tints.extend(pixels.take(width));
        }
        tints
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Process;
    use crate::coverage::tests::synthetic;

    const SHAPES: [DotShape; 5] = [DotShape::Round, DotShape::Ellipse, DotShape::Line, DotShape::Square, DotShape::Diamond];
    const CYAN: InkId = InkId::process(Process::Cyan);

    /// Rows of a page from `top`, `width` pixels wide, with `plane` on the cyan plate.
    fn band(top: u32, width: u32, plane: Vec<u8>) -> Band {
        let height = plane.len() as u32 / width;
        let blank = || vec![0; plane.len()];
        let planes = [plane.clone(), blank(), blank(), blank(), blank()];
        Band { top, page_height: top + height, plates: synthetic(width, height, [70.0, 5.0, 60.0], planes) }
    }

    fn flat(side: u32, tint: u8) -> Band {
        band(0, side, vec![tint; (side * side) as usize])
    }

    /// 8 pixels per cell.
    fn screen(angle: f64, shape: DotShape) -> Screen {
        Screen::new(600.0, 75.0, angle).unwrap().with_shape(shape)
    }

    fn inked(screen: Screen, band: &Band) -> Vec<bool> {
        screen.band(band, CYAN).unwrap().tints().iter().map(|t| *t == 255).collect()
    }

    /// The share of a flat `width` × `height` plate's pixels that is inked, in points.
    fn share(screen: Screen, width: u32, height: u32, tint: u8) -> f64 {
        let plate = band(0, width, vec![tint; (width * height) as usize]);
        let inked: u32 = screen.band(&plate, CYAN).unwrap().bits.iter().map(|byte| byte.count_ones()).sum();
        100.0 * f64::from(inked) / f64::from(width * height)
    }

    #[test]
    fn a_flat_tint_inks_its_share_of_the_pixels() {
        const TINTS: &[u8] = &[26, 77, 128, 179, 230];
        const DARK: &[u8] = &[230];
        for shape in SHAPES {
            let tolerance = if matches!(shape, DotShape::Round | DotShape::Ellipse) { 3.0 } else { 1.0 };
            for angle in [45.0, 90.0, 105.0] {
                // Straight sides that run with the pixel grid or its diagonal need the most cells
                // to average out. Upright lines are the same in every row.
                let (width, height, tints) = match shape {
                    DotShape::Line if angle == 90.0 => (1760, 8, TINTS),
                    DotShape::Square if angle == 90.0 => (1760, 1760, DARK),
                    DotShape::Line | DotShape::Square if angle == 45.0 => (640, 640, DARK),
                    _ => (160, 160, TINTS),
                };
                for &tint in tints {
                    let (got, wanted) = (share(screen(angle, shape), width, height, tint), 100.0 * f64::from(tint) / 255.0);
                    assert!((got - wanted).abs() <= tolerance, "{shape:?} at {angle}°: {wanted:.1}% inks {got:.1}%");
                }
                assert_eq!(share(screen(angle, shape), 20, 20, 0), 0.0, "{shape:?}: paper stays empty");
                assert_eq!(share(screen(angle, shape), 20, 20, 255), 100.0, "{shape:?}: a solid stays solid");
            }
            let tint = flat(40, 102);
            assert_ne!(inked(screen(45.0, shape), &tint), inked(screen(105.0, shape), &tint), "{shape:?}: the angle turns the dots");
        }
    }

    #[test]
    fn a_darker_tint_keeps_the_pixels_of_a_lighter_one() {
        for shape in SHAPES {
            let mut lighter = inked(screen(105.0, shape), &flat(32, 0));
            for tint in 1..=255 {
                let darker = inked(screen(105.0, shape), &flat(32, tint));
                assert!(lighter.iter().zip(&darker).all(|(l, d)| *d || !l), "{shape:?} loses a pixel at {tint}");
                lighter = darker;
            }
        }
    }

    #[test]
    fn bands_join_into_the_page_screened_whole() {
        // A width that isn't whole bytes, and every tint.
        let (width, height) = (61, 50);
        let page: Vec<u8> = (0..width * height).map(|i| (i % 256) as u8).collect();
        for shape in SHAPES {
            let screen = screen(105.0, shape);
            let whole = screen.band(&band(0, width, page.clone()), CYAN).unwrap();
            let mut joined = Vec::new();
            for (i, rows) in page.chunks((width * 7) as usize).enumerate() {
                let part = screen.band(&band(i as u32 * 7, width, rows.to_vec()), CYAN).unwrap();
                assert_eq!((part.top, part.row_bytes), (i as u32 * 7, 8));
                joined.extend(part.bits);
            }
            assert_eq!(joined, whole.bits, "{shape:?}");
        }
    }

    #[test]
    fn values_no_screen_can_have_are_refused() {
        for dpi in [0.0, -600.0, f32::NAN, f32::INFINITY] {
            assert!(matches!(Screen::new(dpi, 60.0, 45.0), Err(ScreenError::Resolution(_))), "{dpi} dpi");
        }
        for frequency in [0.0, -60.0, f64::NAN, f64::INFINITY] {
            assert!(matches!(Screen::new(600.0, frequency, 45.0), Err(ScreenError::Frequency(_))), "{frequency} lpi");
        }
        for angle in [f64::NAN, f64::NEG_INFINITY] {
            assert!(matches!(Screen::new(600.0, 60.0, angle), Err(ScreenError::Angle(_))), "{angle}°");
        }
        assert!(Screen::new(600.0, 300.0, 45.0).is_ok(), "two pixels per cell");
        for (dpi, frequency) in [(600.0, 301.0), (600.0, f64::MAX), (f32::from_bits(1), 60.0)] {
            assert!(matches!(Screen::new(dpi, frequency, 45.0), Err(ScreenError::TooFine { .. })), "{frequency} lpi at {dpi} dpi");
        }

        let screen = screen(45.0, DotShape::Round);
        let sized = |width, height| {
            let mut band = flat(4, 128);
            (band.plates.width, band.plates.height) = (width, height);
            screen.band(&band, CYAN)
        };
        assert!(sized(4, 4).is_ok());
        for (width, height) in [(5, 4), (0, 4), (4, 0), (u32::MAX, u32::MAX)] {
            assert_eq!(sized(width, height), Err(ScreenError::PlateSize), "{width} × {height} pixels");
        }
        assert_eq!(screen.band(&band(0, 1, Vec::new()), CYAN), Err(ScreenError::PlateSize), "an empty plate");
        let mut missing = flat(4, 128);
        missing.plates.planes.clear();
        assert_eq!(screen.band(&missing, CYAN), Err(ScreenError::NoPlate));
    }
}
