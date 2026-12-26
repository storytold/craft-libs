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
//! A cell has few pixels. Where cells line up with the pixel grid they would all ink the same
//! ones, and a tint would round to the levels one cell can show. That happens at multiples of 90°
//! when a cell is a whole number of pixels, at 45° when it is a multiple of 1/√2 pixels, and at
//! angles such as 26.57° and 18.43° when it is a multiple of 1/√5 or 1/√10 pixels. So each cell is
//! moved along and across the screen angle by up to half the width a pixel has in that direction
//! (half a pixel at 90°, 0.71 pixels at 45°), by amounts that depend only on its place in the
//! screen, and tints average out over many cells. Rows of lines move as a whole, to keep the lines
//! straight, and by up to half a pixel at any angle.
//!
//! The largest errors measured over every tint from 10 to 90%, in points of ink:
//!
//! - 75 lpi at 600 dpi and 90° (8 pixels a cell), over 480 × 480 pixels: round and square dots are
//!   within 0.2, against 10.7 and 20.1 if the cells stayed put. Lines are within 2.2, and within
//!   0.5 over 2400 × 2400 pixels.
//! - 45° with cells of 12/√2 pixels, over 480 × 480 pixels: round and square dots are within 0.2,
//!   against 15.1 and 14.9. Lines are within 1.8, and within 2.0 over 2400 × 2400 pixels.
//! - Cells that line up at an angle other than multiples of 45° keep some error, over 480 × 480 and
//!   2400 × 2400 pixels alike: dots are up to 2.4 off at 2 to 3 pixels a cell (round, 26.57°, √5
//!   pixels) and up to 1.5 at 3 to 4 (square, 18.43°, √10 pixels).
//! - Upright lines at 8 pixels a cell: strips 8 lines wide differ by up to 9.4 from each other, as
//!   each line is a whole number of pixels thick.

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

/// The steps from cell to cell of the amounts cells are moved by: the squares of a cell's number
/// times `SQUARE_STEP`, and its number in the other direction times `ALONG_STEP` or
/// `ACROSS_STEP`. All irrational, so the amounts spread evenly and don't repeat.
const SQUARE_STEP: f64 = 0.618_033_988_749_894_9;
const ALONG_STEP: f64 = 0.754_877_666_246_692_7;
const ACROSS_STEP: f64 = 0.569_840_290_998_053_2;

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

    /// (`u`, `v`), in cells, with its cell moved. `pixel` is the side of a pixel in cells, and
    /// `width` how wide a pixel is along the screen's axes, which is its diagonal at 45°.
    fn moved(self, u: f64, v: f64, pixel: f64, width: f64) -> (f64, f64) {
        let (i, j) = (u.floor(), v.floor());
        // A row or a column of cells that moved together would print as a streak. Lines move
        // whole, though, so that they stay straight.
        //
        // Dots move over a pixel's width along the axes, because that is a whole number of the
        // steps pixels make there at 0°, 45° and 90°, where cells can line up with them. The side
        // of a pixel is 1.41 steps at 45°, and moving over that favours some tints for good.
        // At the other angles where cells can line up, the width is a whole number of steps too, but
        // pixels reach only some of the places a step apart (one in five at 26.57°), and a square
        // that wide doesn't cover them evenly, so a small error stays there.
        let (along, across, range) = if self == Self::Line { (0.0, 0.0, pixel) } else { (j * ALONG_STEP, i * ACROSS_STEP, width) };
        // Squared, because multiples of the cell's own number fall into step with some cell sizes.
        let by = |spread: f64| (spread - spread.floor() - 0.5) * range;
        (u + by(i * i * SQUARE_STEP + along), v + by(j * j * SQUARE_STEP + across))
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
                let (u, v) = self.shape.moved(u, v, self.pixel, self.cos.abs() + self.sin.abs());
                self.shape.threshold(u, v) < cuts[usize::from(tint)]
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
        for shape in SHAPES {
            let tolerance = if matches!(shape, DotShape::Round | DotShape::Ellipse) { 3.0 } else { 1.0 };
            for angle in [45.0, 90.0, 105.0] {
                // Lines average out over far more cells than dots. Upright ones are the same in
                // every row.
                let (width, height) = match shape {
                    DotShape::Line if angle == 90.0 => (960, 8),
                    DotShape::Line if angle == 45.0 => (320, 320),
                    _ => (96, 96),
                };
                for tint in [26, 77, 128, 179, 230] {
                    let (got, wanted) = (share(screen(angle, shape), width, height, tint), 100.0 * f64::from(tint) / 255.0);
                    assert!((got - wanted).abs() <= tolerance, "{shape:?} at {angle}°: {wanted:.1}% inks {got:.1}%");
                }
                assert_eq!(share(screen(angle, shape), 20, 20, 0), 0.0, "{shape:?}: paper stays empty");
                assert_eq!(share(screen(angle, shape), 20, 20, 255), 100.0, "{shape:?}: a solid stays solid");
            }
        }
    }

    #[test]
    fn square_dots_keep_their_tone_at_45_degrees_with_cells_on_the_pixel_grid() {
        // Cells of 12/√2 pixels.
        let screen = Screen::new(600.0, 50.0 * 2.0_f64.sqrt(), 45.0).unwrap().with_shape(DotShape::Square);
        for tint in [26, 77, 128, 179, 230] {
            let (got, wanted) = (share(screen, 160, 160, tint), 100.0 * f64::from(tint) / 255.0);
            assert!((got - wanted).abs() <= 1.0, "{wanted:.1}% inks {got:.1}%");
        }
    }

    #[test]
    fn square_dots_along_the_pixel_grid_print_without_streaks() {
        const SIDE: usize = 320;
        // 8 cells.
        const STRIP: usize = 64;
        let pixels = inked(screen(90.0, DotShape::Square), &flat(SIDE as u32, 179));
        let (mut columns, mut rows) = ([0; SIDE / STRIP], [0; SIDE / STRIP]);
        for (i, _) in pixels.iter().enumerate().filter(|(_, inked)| **inked) {
            columns[i % SIDE / STRIP] += 1;
            rows[i / SIDE / STRIP] += 1;
        }
        for (strips, name) in [(columns, "columns"), (rows, "rows")] {
            let spread: usize = strips.iter().max().unwrap() - strips.iter().min().unwrap();
            let points = 100.0 * spread as f64 / (SIDE * STRIP) as f64;
            assert!(points < 2.0, "strips of {name} differ by {points:.1} points: {strips:?}");
        }
    }

    #[test]
    fn every_shape_and_angle_gives_other_pixels() {
        let tint = flat(40, 102);
        for (i, shape) in SHAPES.into_iter().enumerate() {
            let pixels = inked(screen(45.0, shape), &tint);
            assert!(pixels != inked(screen(105.0, shape), &tint), "{shape:?}: the angle turns the dots");
            for other in &SHAPES[i + 1..] {
                assert!(pixels != inked(screen(45.0, *other), &tint), "{shape:?} and {other:?} are alike");
            }
        }

        // One upright cell of 100 pixels a side, with a dot of 20%: its width and height, and the
        // share of that box it fills.
        const SIDE: usize = 100;
        let dot = |shape| {
            let pixels = inked(Screen::new(600.0, 6.0, 0.0).unwrap().with_shape(shape), &flat(SIDE as u32, 51));
            let places = || pixels.iter().enumerate().filter(|(_, inked)| **inked).map(|(i, _)| (i % SIDE, i / SIDE));
            let length = |of: fn((usize, usize)) -> usize| (places().map(of).max().unwrap() - places().map(of).min().unwrap() + 1) as f64;
            let (width, height) = (length(|(x, _)| x), length(|(_, y)| y));
            (width, height, places().count() as f64 / (width * height))
        };
        let (square, diamond, round, ellipse) = (dot(DotShape::Square), dot(DotShape::Diamond), dot(DotShape::Round), dot(DotShape::Ellipse));
        assert!(square.2 > 0.95, "a square fills its box: {square:?}");
        assert!((0.4..0.6).contains(&diamond.2), "a diamond fills half of its box: {diamond:?}");
        assert!(diamond.2 < round.2 && round.2 < square.2, "a round dot lies between the two: {round:?}");
        assert!((round.0 - round.1).abs() <= 1.0, "a round dot is as wide as high: {round:?}");
        assert!(ellipse.0 > 1.2 * ellipse.1, "an ellipse is longer along the angle: {ellipse:?}");
    }

    #[test]
    fn lines_run_clockwise_from_the_horizontal_by_the_angle() {
        // Going 56 pixels right and 15 down is a turn of 15° clockwise, to within 0.01°.
        const SIDE: usize = 160;
        let (right, down) = (56, 15);
        let pixels = inked(screen(15.0, DotShape::Line), &flat(SIDE as u32, 128));
        let mut changes = 0;
        for y in 0..SIDE - down {
            for x in 0..SIDE - right {
                changes += usize::from(pixels[y * SIDE + x] != pixels[(y + down) * SIDE + x + right]);
            }
        }
        let compared = (SIDE - down) * (SIDE - right);
        assert!(changes * 50 < compared, "{changes} of {compared} pixels change along the lines");
    }

    #[test]
    fn an_inch_holds_as_many_lines_as_the_frequency() {
        // Upright lines across 600 pixels at 600 dpi; the first pixel lies between two lines.
        let row = inked(screen(90.0, DotShape::Line), &band(0, 600, vec![128; 600]));
        let lines = row.windows(2).filter(|pair| !pair[0] && pair[1]).count();
        assert_eq!(lines, 75);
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
