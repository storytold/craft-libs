//! How artwork laid on a photographed surface shifts to follow its relief.
//!
//! [`SurfaceOffsets::from_height`] reads a depth or height picture, and
//! [`SurfaceOffsets::from_shading`] estimates folds from the light and dark of the photo itself.
//! Both reduce the picture to a grid of at most [`MAX_GRID_SIDE`] samples on its longer side and
//! give one offset per grid sample. The point `p` of the photo shows the artwork's point
//! `p + offset(p) × scale`, where the caller picks `scale`, a length in its own units.
//! [`SurfaceOffsets::place`] is the way back: where on the photo a point of the flat artwork lands.
//!
//! Colors are read as given, with components from 0 to 1 and straight alpha. An alpha or luminance
//! outside that range counts as the nearer end of it. A transparent or non-finite pixel counts for
//! nothing, and an area without any other pixel lies at mid height.

use crate::luminance;

/// The longer side of the grid a picture is reduced to.
pub const MAX_GRID_SIDE: usize = 192;

/// The most pixels of a picture that are read.
pub const MAX_PIXELS: u64 = 1 << 30;

/// The largest offset on either axis. It covers a displacement map of 8-bit levels with 128 for no
/// offset and 240 levels to an offset of 1, which holds -8/15 to 127/240: a caller that stores
/// such a map clamps the largest offsets to level 255.
pub const MAX_OFFSET: f32 = 8.0 / 15.0;

const PLACE_TOLERANCE: f64 = 1e-9;

/// Why a picture gives no [`SurfaceOffsets`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum ReliefError {
    /// The picture has no pixels.
    #[error("the picture is empty")]
    Empty,
    /// The picture has more than [`MAX_PIXELS`] pixels.
    #[error("the picture is over {} pixels", MAX_PIXELS)]
    TooLarge,
    /// The caller ended the reading of the picture.
    #[error("the reading of the picture was stopped")]
    Stopped,
    /// Every pixel is transparent or not finite.
    #[error("the picture has no visible pixels")]
    Transparent,
    /// A grid given to [`SurfaceOffsets::new`] has a side of 0 or over [`MAX_GRID_SIDE`], or
    /// another number of offsets than samples.
    #[error("the grid's sides must be 1 to {}, with one offset per sample", MAX_GRID_SIDE)]
    BadGrid,
    /// An offset given to [`SurfaceOffsets::new`] is not finite or is beyond [`MAX_OFFSET`].
    #[error("each offset must be a number from -{0} to {0}", MAX_OFFSET)]
    BadOffset,
}

/// The offsets of a surface on a grid over its picture, row by row from the top.
#[derive(Clone, Debug, PartialEq)]
pub struct SurfaceOffsets {
    width: usize,
    height: usize,
    offsets: Vec<[f32; 2]>,
}

impl SurfaceOffsets {
    /// The offsets of the surface whose height is the luminance of a `width × height` picture,
    /// white nearest. Each point moves with the slope around it, and artwork is packed closer
    /// together, away from the middle of its row and column, where the surface is steep.
    ///
    /// `pixel` gives the pixel at a column and row, each asked for once, row by row. `None` ends
    /// the reading with [`ReliefError::Stopped`], so a caller can cancel it.
    pub fn from_height(width: usize, height: usize, pixel: impl Fn(usize, usize) -> Option<[f32; 4]>) -> Result<Self, ReliefError> {
        let (w, h, field) = reduce(width, height, pixel)?;
        Ok(project(w, h, &field))
    }

    /// The offsets of the folds that a `width × height` photo shows as light and dark. A smooth
    /// change of light across the photo and texture without a direction give almost none. `pixel`
    /// is read as in [`Self::from_height`].
    pub fn from_shading(width: usize, height: usize, pixel: impl Fn(usize, usize) -> Option<[f32; 4]>) -> Result<Self, ReliefError> {
        let (w, h, mut field) = reduce(width, height, pixel)?;
        for v in &mut field {
            *v = v.sqrt();
        }
        Ok(folds(w, h, &field))
    }

    /// Offsets kept from an earlier reading, such as those saved in a document.
    pub fn new(width: usize, height: usize, offsets: Vec<[f32; 2]>) -> Result<Self, ReliefError> {
        let sides = 1..=MAX_GRID_SIDE;
        if !sides.contains(&width) || !sides.contains(&height) || offsets.len() != width * height {
            return Err(ReliefError::BadGrid);
        }
        if offsets.iter().flatten().any(|v| !v.is_finite() || v.abs() > MAX_OFFSET) {
            return Err(ReliefError::BadOffset);
        }
        Ok(Self { width, height, offsets })
    }

    /// The same offsets on a grid of at most `side` samples on its longer side, each the average
    /// of the samples it stands for. A smaller grid is returned as it is, and a `side` of 0 counts
    /// as 1.
    pub fn reduced(&self, side: usize) -> Self {
        let step = self.width.max(self.height).div_ceil(side.max(1));
        let (width, height) = (self.width.div_ceil(step), self.height.div_ceil(step));
        let mut sums = vec![[0.0_f64; 2]; width * height];
        for (y, row) in self.offsets.chunks_exact(self.width).enumerate() {
            for (x, offset) in row.iter().enumerate() {
                for (to_row, tall) in shares(y, self.height, height) {
                    for (to_col, wide) in shares(x, self.width, width) {
                        let share = wide * tall;
                        for (sum, o) in sums[to_row * width + to_col].iter_mut().zip(offset) {
                            *sum += f64::from(*o) * share;
                        }
                    }
                }
            }
        }
        let area = (self.width * self.height) as f64;
        let offsets = sums.into_iter().map(|sum| sum.map(|v| ((v / area) as f32).clamp(-MAX_OFFSET, MAX_OFFSET))).collect();
        Self { width, height, offsets }
    }

    /// Columns of the grid.
    pub fn width(&self) -> usize {
        self.width
    }

    /// Rows of the grid.
    pub fn height(&self) -> usize {
        self.height
    }

    /// The `[x, y]` offsets, row by row, each within [`MAX_OFFSET`] of 0.
    pub fn offsets(&self) -> &[[f32; 2]] {
        &self.offsets
    }

    /// The offset at `(u, v)` of the picture, from `(0, 0)` at its upper-left corner to `(1, 1)`,
    /// between the four nearest samples. A point outside takes the nearest edge, and a non-finite
    /// one `[0, 0]`.
    pub fn sample(&self, u: f64, v: f64) -> [f64; 2] {
        if !u.is_finite() || !v.is_finite() {
            return [0.0; 2];
        }
        let axis = |t: f64, n: usize| {
            let at = (t * n as f64 - 0.5).clamp(0.0, (n - 1) as f64);
            let low = at as usize;
            (low, (low + 1).min(n - 1), at - low as f64)
        };
        let (left, right, fx) = axis(u, self.width);
        let (top, bottom, fy) = axis(v, self.height);
        let mut out = [0.0; 2];
        for (row, wy) in [(top, 1.0 - fy), (bottom, fy)] {
            for (col, wx) in [(left, 1.0 - fx), (right, fx)] {
                let offset = self.offsets[row * self.width + col];
                for (sum, o) in out.iter_mut().zip(offset) {
                    *sum += f64::from(o) * wx * wy;
                }
            }
        }
        out
    }

    /// Where on the picture the flat artwork's point `(u, v)` lands: the point `p` with
    /// `p + sample(p) × scale` within a billionth of `(u, v)`. `scale` is a share of the picture's width and of its
    /// height. The point may lie outside the picture. Where several points match, it is one of
    /// them, not always the nearest to `(u, v)`. Returns `None` if no point matches or an input
    /// is not finite.
    pub fn place(&self, u: f64, v: f64, scale: [f64; 2]) -> Option<[f64; 2]> {
        const STEPS: usize = 32;
        const HALVINGS: i32 = 12;
        /// Within one cell the offsets change evenly enough for this distance to give their slope.
        const APART: f64 = 1e-6;
        let target = [u, v];
        if !target.into_iter().chain(scale).all(f64::is_finite) {
            return None;
        }
        if scale == [0.0; 2] {
            return Some(target);
        }
        let missed = |p: [f64; 2]| {
            let offset = self.sample(p[0], p[1]);
            [u - (p[0] + offset[0] * scale[0]), v - (p[1] + offset[1] * scale[1])]
        };
        let length = |[x, y]: [f64; 2]| x.hypot(y);
        // The step to the point if the offsets kept changing as they do at `p`.
        let step = |p: [f64; 2], miss: [f64; 2]| {
            let slope = |dx: f64, dy: f64| {
                let (a, b) = (missed([p[0] - dx, p[1] - dy]), missed([p[0] + dx, p[1] + dy]));
                [(a[0] - b[0]) / (2.0 * APART), (a[1] - b[1]) / (2.0 * APART)]
            };
            let ([xx, yx], [xy, yy]) = (slope(APART, 0.0), slope(0.0, APART));
            let det = xx * yy - xy * yx;
            [(yy * miss[0] - xy * miss[1]) / det, (xx * miss[1] - yx * miss[0]) / det]
        };
        let mut p = target;
        let mut miss = missed(p);
        for _ in 0..STEPS {
            if length(miss) <= PLACE_TOLERANCE {
                return Some(p);
            }
            // Try shorter steps, then step in the direction of the residual if needed.
            let steps = [step(p, miss), miss].into_iter().flat_map(|d| (0..HALVINGS).map(move |n| d.map(|v| v * 0.5_f64.powi(n))));
            let nearer = steps
                .map(|d| [p[0] + d[0], p[1] + d[1]])
                .filter(|next| next.iter().all(|v| v.is_finite()))
                .map(|next| (next, missed(next)))
                .find(|(_, left)| length(*left) < length(miss));
            match nearer {
                Some(next) => (p, miss) = next,
                None => break,
            }
        }
        if length(miss) <= PLACE_TOLERANCE { Some(p) } else { self.search_place(target, scale, missed) }
    }

    fn search_place(&self, target: [f64; 2], scale: [f64; 2], missed: impl Fn([f64; 2]) -> [f64; 2]) -> Option<[f64; 2]> {
        let [u, v] = target;
        let mut best: Option<[f64; 2]> = None;
        let mut nearest = f64::INFINITY;
        let mut consider = |point: [f64; 2]| {
            let miss = missed(point);
            if point.iter().all(|v| v.is_finite()) && miss[0].hypot(miss[1]) <= PLACE_TOLERANCE {
                let distance = (point[0] - u).hypot(point[1] - v);
                if best.is_none() || distance < nearest {
                    best = Some(point);
                    nearest = distance;
                }
            }
        };
        // The maximum displacement bounds the search, including past the outer sample centers.
        let bounds = |i: usize, n: usize, axis: usize| {
            let center = |j: usize| (j as f64 + 0.5) / n as f64;
            let t = target[axis];
            let reach = f64::from(MAX_OFFSET) * scale[axis].abs();
            let lo = (t - reach).max(if i == 0 { f64::MIN } else { center(i - 1) });
            let hi = (t + reach).min(if i == n { f64::MAX } else { center(i) });
            (lo <= hi).then_some([lo, hi])
        };
        for row in 0..=self.height {
            let Some(y) = bounds(row, self.height, 1) else { continue };
            for col in 0..=self.width {
                let Some(x) = bounds(col, self.width, 0) else { continue };
                let corner = |x, y| {
                    let offset = self.sample(x, y);
                    // Halve the residual before subtracting to keep it finite at large scales.
                    [(u - x) * 0.5 - offset[0] * (scale[0] * 0.5), (v - y) * 0.5 - offset[1] * (scale[1] * 0.5)]
                };
                let corners = [corner(x[0], y[0]), corner(x[1], y[0]), corner(x[0], y[1]), corner(x[1], y[1])];
                // Each component stays between its corner values throughout the cell.
                if (0..2).any(|i| corners.iter().all(|p| p[i] > PLACE_TOLERANCE * 0.5) || corners.iter().all(|p| p[i] < -PLACE_TOLERANCE * 0.5)) {
                    continue;
                }
                solve_cell(x, y, target, corners, &mut consider);
            }
        }
        best
    }
}

// Solve two bilinear equations in the unit square. Try both axes so a root where an entire
// row or column matches can also be found.
fn solve_cell(x: [f64; 2], y: [f64; 2], target: [f64; 2], corners: [[f64; 2]; 4], mut consider: impl FnMut([f64; 2])) {
    const ROUNDING: f64 = 16.0 * f64::EPSILON;
    let project = |[lo, hi]: [f64; 2], value: f64| if lo == hi { 0.0 } else { (value.clamp(lo, hi) - lo) / (hi - lo) };
    let interpolate = |[lo, hi]: [f64; 2], t: f64| lo * (1.0 - t) + hi * t;
    for swap in [false, true] {
        let (along, across, aim, order) = if swap { (y, x, [target[1], target[0]], [0, 2, 1, 3]) } else { (x, y, target, [0, 1, 2, 3]) };
        // Write each residual as a + b*s + (c + d*s)*t. Scale the equations before
        // multiplying coefficients to eliminate t.
        let equation = |axis: usize| {
            let values = order.map(|i| corners[i][axis]);
            let largest = values.iter().fold(0.0_f64, |m, v| m.max(v.abs()));
            if largest == 0.0 {
                return [0.0; 4];
            }
            let [a, right, bottom, diagonal] = values.map(|v| v / largest);
            [a, right - a, bottom - a, (diagonal - bottom) - (right - a)]
        };
        let [a, b, c, d] = equation(0);
        let [e, f, g, h] = equation(1);
        let mut at = |s: f64| {
            let (left, right) = (a + b * s, e + f * s);
            let (slope_left, slope_right) = (c + d * s, g + h * s);
            let (value, slope) = if slope_left.abs() >= slope_right.abs() { (left, slope_left) } else { (right, slope_right) };
            let mut emit = |t: f64| {
                if (-ROUNDING..=1.0 + ROUNDING).contains(&t) {
                    let (p, q) = (interpolate(along, s), interpolate(across, t.clamp(0.0, 1.0)));
                    consider(if swap { [q, p] } else { [p, q] });
                }
            };
            if slope != 0.0 {
                emit(-value / slope);
            }
            if slope.abs().max(left.abs()).max(right.abs()) <= ROUNDING {
                emit(project(across, aim[1]));
            }
        };
        let resultant = [a * g - e * c, (a * h - e * d) + (b * g - f * c), b * h - f * d];
        // When the equations share a curve, every resultant term is zero: a few points of it are
        // enough, since each of them is a match.
        let shared = [0.0, 1.0, project(along, aim[0])].into_iter().filter(|_| resultant.iter().all(|v| v.abs() <= ROUNDING));
        for s in quadratic_roots(resultant[2], resultant[1], resultant[0]).into_iter().chain(shared) {
            if (-ROUNDING..=1.0 + ROUNDING).contains(&s) {
                at(s.clamp(0.0, 1.0));
            }
        }
    }
}

/// The roots of `a*s² + b*s + c`, with a root that is missing not finite. `a` can be 0.
fn quadratic_roots(a: f64, b: f64, c: f64) -> [f64; 2] {
    let largest = a.abs().max(b.abs()).max(c.abs());
    let [a, b, c] = [a, b, c].map(|v| v / largest);
    let square = b * b;
    let product = 4.0 * a * c;
    let discriminant = square - product;
    if discriminant < -f64::EPSILON * (square + product.abs()) {
        return [f64::NAN; 2];
    }
    if discriminant <= 0.0 {
        return [-0.5 * b / a, f64::NAN];
    }
    // Compute the larger numerator directly and recover the other root from the product.
    let q = -0.5 * (b + discriminant.sqrt().copysign(b));
    [q / a, c / q]
}

/// The samples of a side of `to` that sample `i` of the same side in `from` reaches into, two at
/// most, and how much of each it covers. `to` is at most `from`. Every sample of the smaller side
/// is covered by `from` in all.
fn shares(i: usize, from: usize, to: usize) -> [(usize, f64); 2] {
    let (i, from, to) = (i as u64, from as u64, to as u64);
    let (first, last) = (i * to / from, ((i + 1) * to - 1) / from);
    let head = if first == last { to } else { last * from - i * to };
    [(first as usize, head as f64), (last as usize, (to - head) as f64)]
}

/// The sums of a row of `width` pixels over the cells of `line`, each pixel counted by its
/// [`shares`]. `read` is called once for each column, from the left. `line` has 1 to `width` cells.
fn reduce_row(width: usize, line: &mut [[f64; 2]], read: impl Fn(usize) -> Result<[f64; 2], ReliefError>) -> Result<(), ReliefError> {
    let cells = line.len() as u64;
    let mut x = 0;
    // The part of a pixel on the edge of two cells that the next cell takes.
    let mut rest = [0.0; 2];
    for (col, cell) in line.iter_mut().enumerate() {
        let end = (col as u64 + 1) * width as u64;
        let (whole, part) = ((end / cells) as usize, end % cells);
        let mut inside = [0.0; 2];
        for column in x..whole {
            let [light, alpha] = read(column)?;
            inside[0] += light;
            inside[1] += alpha;
        }
        *cell = [0, 1].map(|i| rest[i] + inside[i] * cells as f64);
        x = whole;
        rest = [0.0; 2];
        if part > 0 {
            let edge = read(whole)?;
            for i in 0..2 {
                cell[i] += edge[i] * part as f64;
                rest[i] = edge[i] * (cells - part) as f64;
            }
            x += 1;
        }
    }
    Ok(())
}

/// The picture's luminance on the grid, smoothed, from 0 to 1.
fn reduce(width: usize, height: usize, pixel: impl Fn(usize, usize) -> Option<[f32; 4]>) -> Result<(usize, usize, Vec<f32>), ReliefError> {
    if width == 0 || height == 0 {
        return Err(ReliefError::Empty);
    }
    if (width as u64).checked_mul(height as u64).is_none_or(|pixels| pixels > MAX_PIXELS) {
        return Err(ReliefError::TooLarge);
    }
    let step = width.max(height).div_ceil(MAX_GRID_SIDE);
    let (w, h) = (width.div_ceil(step), height.div_ceil(step));
    let mut sums = vec![0.0_f64; w * h];
    let mut weights = vec![0.0_f64; w * h];
    // The light and the opacity of a pixel, both 0 for one that counts for nothing.
    let read = |x: usize, y: usize| {
        let p = pixel(x, y).ok_or(ReliefError::Stopped)?;
        if !p.iter().all(|c| c.is_finite()) {
            return Ok([0.0; 2]);
        }
        let alpha = f64::from(p[3].clamp(0.0, 1.0));
        Ok([f64::from(luminance(p).clamp(0.0, 1.0)) * alpha, alpha])
    };
    let mut line = vec![[0.0_f64; 2]; w];
    for y in 0..height {
        reduce_row(width, &mut line, |x| read(x, y))?;
        for (row, tall) in shares(y, height, h) {
            let cells = row * w..(row + 1) * w;
            for ((sum, weight), [light, alpha]) in sums[cells.clone()].iter_mut().zip(&mut weights[cells]).zip(&line) {
                *sum += light * tall;
                *weight += alpha * tall;
            }
        }
    }
    let largest = weights.iter().copied().fold(0.0_f64, f64::max);
    if largest == 0.0 {
        return Err(ReliefError::Transparent);
    }
    // A uniform change in alpha scales both parts equally.
    for value in sums.iter_mut().chain(&mut weights) {
        *value /= largest;
    }
    let weights = blur(&weights, w, h, 3.0);
    let field = blur(&sums, w, h, 3.0)
        .into_iter()
        .zip(weights)
        .map(|(value, weight)| if weight > 0.0 { (value / weight).clamp(0.0, 1.0) as f32 } else { 0.5 })
        .collect();
    Ok((w, h, field))
}

/// The offsets of a height field: the slope around each sample, and the length of the surface
/// from the middle of its row and column, which is longer than its picture where it is steep.
fn project(w: usize, h: usize, field: &[f32]) -> SurfaceOffsets {
    let radius = (w.min(h) / 13).clamp(3, 14);
    let relief = w.min(h) as f32 * 0.32;
    let excess = |a: f32, b: f32| (1.0 + ((b - a) * relief).powi(2)).sqrt() - 1.0;
    let mut along_x = vec![0.0_f32; w * h];
    let mut along_y = vec![0.0_f32; w * h];
    for y in 0..h {
        for x in 0..w {
            let i = y * w + x;
            if x > 0 {
                along_x[i] = along_x[i - 1] + excess(field[i - 1], field[i]);
            }
            if y > 0 {
                along_y[i] = along_y[i - w] + excess(field[i - w], field[i]);
            }
        }
    }
    let mut offsets = Vec::with_capacity(w * h);
    for y in 0..h {
        for x in 0..w {
            let i = y * w + x;
            let dx = field[y * w + (x + radius).min(w - 1)] - field[y * w + x.saturating_sub(radius)];
            let dy = field[(y + radius).min(h - 1) * w + x] - field[y.saturating_sub(radius) * w + x];
            let wrap_x = (along_x[i] - along_x[y * w + w / 2]) / w as f32;
            let wrap_y = (along_y[i] - along_y[h / 2 * w + x]) / h as f32;
            let limit = |v: f32| v.clamp(-MAX_OFFSET, MAX_OFFSET);
            offsets.push([limit(dx * 0.45 + wrap_x * 9.0), limit(dy * 0.45 + wrap_y * 9.0)]);
        }
    }
    SurfaceOffsets { width: w, height: h, offsets }
}

/// A field sampled between its grid points, with the nearest edge outside it.
fn between(field: &[f32], w: usize, h: usize, x: f32, y: f32) -> f32 {
    let u = x.clamp(0.0, (w - 1) as f32);
    let v = y.clamp(0.0, (h - 1) as f32);
    let (left, top) = (u as usize, v as usize);
    let (right, bottom) = ((left + 1).min(w - 1), (top + 1).min(h - 1));
    let row = |j: usize| field[j * w + left] * (1.0 - u.fract()) + field[j * w + right] * u.fract();
    row(top) * (1.0 - v.fract()) + row(bottom) * v.fract()
}

/// The offsets of the folds in a photo's lightness. Relief is taken at two scales against the
/// broad light of the photo, and each point moves across the fold it lies on, as far as the
/// lightness around it agrees on one direction.
fn folds(w: usize, h: usize, luma: &[f32]) -> SurfaceOffsets {
    let medium = blur(luma, w, h, 6.0);
    let broad = blur(&medium, w, h, 15.0);
    let ambient = blur(&broad, w, h, 25.0);
    let relief: Vec<f32> = (0..w * h).map(|i| 0.55 * (luma[i] - medium[i]) + 0.8 * (medium[i] - broad[i]) + 0.45 * (broad[i] - ambient[i])).collect();
    let mut xx = vec![0.0_f32; w * h];
    let mut xy = vec![0.0_f32; w * h];
    let mut yy = vec![0.0_f32; w * h];
    for y in 0..h {
        for x in 0..w {
            let i = y * w + x;
            let dx = relief[y * w + (x + 1).min(w - 1)] - relief[y * w + x.saturating_sub(1)];
            let dy = relief[(y + 1).min(h - 1) * w + x] - relief[y.saturating_sub(1) * w + x];
            xx[i] = dx * dx;
            xy[i] = dx * dy;
            yy[i] = dy * dy;
        }
    }
    let (xx, xy, yy) = (blur(&xx, w, h, 4.0), blur(&xy, w, h, 4.0), blur(&yy, w, h, 4.0));
    let surface = blur(&relief, w, h, 1.5);
    let radius = (w.min(h) / 15).clamp(3, 12);
    let mut offsets = Vec::with_capacity(w * h);
    for y in 0..h {
        for x in 0..w {
            let i = y * w + x;
            let coherence = (xx[i] - yy[i]).hypot(2.0 * xy[i]) / (xx[i] + yy[i] + 0.000_03);
            let angle = 0.5 * (2.0 * xy[i]).atan2(xx[i] - yy[i]);
            let (ny, nx) = angle.sin_cos();
            let sample = |t: f32| between(&surface, w, h, x as f32 + nx * t, y as f32 + ny * t);
            let arc = |direction: f32| {
                let mut previous = surface[i];
                let mut length = 0.0;
                for t in 1..=radius {
                    let current = sample(t as f32 * direction);
                    length += (1.0 + ((current - previous) * 20.0).powi(2)).sqrt() - 1.0;
                    previous = current;
                }
                length / radius as f32
            };
            // The direction has no sign. Turned around, both terms change sign with it, so the
            // offset stays the same.
            let half = (radius / 2) as f32;
            let tilt = (sample(half) - sample(-half)) * 3.2;
            let compression = (arc(-1.0) - arc(1.0)) * 1.4;
            let offset = 0.49 * (coherence * (tilt + compression) / 0.49).tanh();
            offsets.push([nx * offset, ny * offset]);
        }
    }
    SurfaceOffsets { width: w, height: h, offsets }
}

/// A Gaussian blur with the edge samples repeated outside the plane.
fn blur<T>(src: &[T], w: usize, h: usize, sigma: f32) -> Vec<T>
where
    T: Copy + Default + From<f32> + std::ops::Mul<Output = T> + std::ops::AddAssign + std::iter::Sum,
{
    let radius = (sigma * 3.0).ceil() as usize;
    let mut kernel: Vec<f32> = (0..=2 * radius).map(|i| (-(i as f32 - radius as f32).powi(2) / (2.0 * sigma * sigma)).exp()).collect();
    let total: f32 = kernel.iter().sum();
    for k in &mut kernel {
        *k /= total;
    }
    let nearest = |at: usize, tap: usize, n: usize| (at + tap).saturating_sub(radius).min(n - 1);
    let mut rows = vec![T::default(); src.len()];
    for (out, row) in rows.chunks_exact_mut(w).zip(src.chunks_exact(w)) {
        for (x, o) in out.iter_mut().enumerate() {
            *o = kernel.iter().enumerate().map(|(tap, &k)| T::from(k) * row[nearest(x, tap, w)]).sum();
        }
    }
    let mut out = vec![T::default(); src.len()];
    for (y, line) in out.chunks_exact_mut(w).enumerate() {
        for (tap, &k) in kernel.iter().enumerate() {
            let from = nearest(y, tap, h) * w;
            for (o, v) in line.iter_mut().zip(&rows[from..from + w]) {
                *o += T::from(k) * *v;
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn gray(v: f32) -> Option<[f32; 4]> {
        Some([v, v, v, 1.0])
    }

    /// A smooth bump in the middle of a `side × side` picture, 1 at its top.
    fn bump(side: usize) -> impl Fn(usize, usize) -> Option<[f32; 4]> {
        move |x, y| {
            let c = side as f32 / 2.0;
            let d = ((x as f32 + 0.5 - c).powi(2) + (y as f32 + 0.5 - c).powi(2)) / (c * 0.4).powi(2);
            gray((-d).exp())
        }
    }

    fn largest(o: &SurfaceOffsets) -> f32 {
        o.offsets().iter().flatten().fold(0.0, |m, v| m.max(v.abs()))
    }

    #[test]
    fn a_flat_surface_leaves_the_artwork_where_it_is() {
        for o in [SurfaceOffsets::from_height(90, 40, |_, _| gray(0.7)).unwrap(), SurfaceOffsets::from_shading(90, 40, |_, _| gray(0.7)).unwrap()] {
            assert!(largest(&o) < 1e-3, "{}", largest(&o));
            let [x, y] = o.place(0.3, 0.8, [0.2, 0.2]).unwrap();
            assert!((x - 0.3).abs() < 1e-3 && (y - 0.8).abs() < 1e-3);
        }
    }

    /// Two of these 383 columns less a sliver go into each of the 192 samples, all equally gray.
    #[test]
    fn fine_stripes_that_miss_the_grid_give_no_relief() {
        let o = SurfaceOffsets::from_height(383, 383, |x, _| gray((x % 2) as f32)).unwrap();
        assert_eq!(o.width(), 192);
        assert!(largest(&o) < 1e-3, "{}", largest(&o));
    }

    /// A pixel inside one cell counts there in full, and one on an edge counts in both cells by
    /// how much of it each covers. Each column is read once, from the left.
    #[test]
    fn a_row_is_shared_out_by_the_area_each_cell_covers() {
        for (width, cells) in [(1, 1), (7, 1), (5, 5), (5, 3), (5, 4), (383, 192), (3859, 184)] {
            let pixel = |x: usize| [((x * 7) % 11) as f64, (x % 3) as f64];
            let mut expected = vec![[0.0; 2]; cells];
            for x in 0..width {
                for (col, wide) in shares(x, width, cells) {
                    for (sum, v) in expected[col].iter_mut().zip(pixel(x)) {
                        *sum += v * wide;
                    }
                }
            }
            let mut line = vec![[f64::NAN; 2]; cells];
            let next = std::cell::Cell::new(0);
            reduce_row(width, &mut line, |x| {
                assert_eq!(x, next.replace(x + 1));
                Ok(pixel(x))
            })
            .unwrap();
            assert_eq!((next.get(), line), (width, expected), "{width} to {cells}");
        }
    }

    /// Pixels on the edge of two cells, partly see-through, count the same in rows and columns.
    #[test]
    fn a_picture_on_its_side_reduces_to_the_same_field_on_its_side() {
        let (width, height) = (385, 290);
        let pixel = |x: usize, y: usize| {
            let v = ((x * x + 3 * y * x + 5 * y) % 97) as f32 / 96.0;
            Some([v, v, v, ((x + 2 * y) % 5) as f32 / 4.0])
        };
        let (w, h, field) = reduce(width, height, pixel).unwrap();
        let (turned_w, turned_h, turned) = reduce(height, width, |x, y| pixel(y, x)).unwrap();
        assert_eq!((w, h), (turned_h, turned_w));
        assert!(width % w > 0 && height % h > 0);
        for (i, v) in field.iter().enumerate() {
            let other = turned[i % w * h + i / w];
            assert!((v - other).abs() < 1e-5, "{i}: {v} {other}");
        }
    }

    /// Steep ridges reach both ends of a map with 128 for no offset and 240 levels to an offset
    /// of 1.
    #[test]
    fn steep_depth_reaches_the_whole_range_of_a_displacement_map() {
        let o = SurfaceOffsets::from_height(192, 192, |x, _| gray(if (x / 12).is_multiple_of(2) { 0.0 } else { 1.0 })).unwrap();
        let levels = || o.offsets().iter().flatten().map(|v| 128.0 + 240.0 * v);
        assert!(levels().fold(128.0, f32::min).abs() < 1e-3 && levels().fold(128.0, f32::max) >= 255.0, "{}", largest(&o));
        assert_eq!(SurfaceOffsets::new(o.width(), o.height(), o.offsets().to_vec()), Ok(o));
    }

    /// Artwork on a raised bump spreads near the top and packs together past its sides, on both
    /// sides alike, and the rows are read as the columns are.
    #[test]
    fn a_bump_spreads_the_artwork_at_its_top_and_packs_it_at_its_sides() {
        let o = SurfaceOffsets::from_height(120, 120, bump(120)).unwrap();
        let scale = [0.15, 0.15];
        let across = |u: f64| o.place(u, 0.5, scale).unwrap()[0];
        assert!(across(0.46) < 0.46 && across(0.54) > 0.54, "{} {}", across(0.46), across(0.54));
        assert!(across(0.2) > 0.2 && across(0.8) < 0.8, "{} {}", across(0.2), across(0.8));
        let (row, column) = (o.sample(0.35, 0.5), o.sample(0.5, 0.35));
        assert!((row[0] - column[1]).abs() < 1e-4, "{row:?} {column:?}");
        // The picture inverted is a hollow, which draws the artwork in.
        let hollow = SurfaceOffsets::from_height(120, 120, |x, y| gray(1.0 - bump(120)(x, y).unwrap()[0])).unwrap();
        assert!(hollow.place(0.46, 0.5, scale).unwrap()[0] > 0.46);
    }

    #[test]
    fn a_placed_point_shows_the_artwork_point_it_came_from() {
        let o = SurfaceOffsets::from_height(120, 80, bump(100)).unwrap();
        let scale = [0.05, 0.08];
        for (u, v) in [(0.2, 0.3), (0.5, 0.5), (0.7, 0.4)] {
            let p = o.place(u, v, scale).unwrap();
            let shift = o.sample(p[0], p[1]);
            assert!((p[0] + shift[0] * scale[0] - u).abs() < 1e-3 && (p[1] + shift[1] * scale[1] - v).abs() < 1e-3, "{u} {v}: {p:?}");
        }
        // Offsets that change over a short stretch have one answer too, on their steepest part.
        let step = SurfaceOffsets::new(8, 1, (0..8).map(|x| [if x < 4 { -0.5 } else { 0.5 }, 0.0]).collect()).unwrap();
        let p = step.place(0.6, 0.5, [0.5, 0.0]).unwrap();
        assert!((p[0] + step.sample(p[0], p[1])[0] * 0.5 - 0.6).abs() < 1e-3, "{p:?}");
        // So do offsets that slant the artwork while they move it along the slant.
        let slant = SurfaceOffsets::new(1, 2, vec![[-0.5, 0.5], [0.5, 0.5]]).unwrap();
        let [x, y] = slant.place(0.3, 0.475, [2.0, 0.2]).unwrap();
        assert!((x - 0.8).abs() < 1e-3 && (y - 0.375).abs() < 1e-3, "{x} {y}");
    }

    #[test]
    fn placement_searches_past_a_nearly_flat_cell() {
        let offsets = [257.0 / 1024.0, -0.249_023_42];
        let row = SurfaceOffsets::new(2, 1, offsets.map(|x| [x, 0.0]).to_vec()).unwrap();
        let column = SurfaceOffsets::new(1, 2, offsets.map(|y| [0.0, y]).to_vec()).unwrap();
        let [x, y] = row.place(0.5, 0.5, [1.0, 0.0]).unwrap();
        assert!((x - (0.5 - f64::from(offsets[0]))).abs() < 1e-9 && y == 0.5);
        let [x, y] = column.place(0.5, 0.5, [0.0, 1.0]).unwrap();
        assert!(x == 0.5 && (y - (0.5 - f64::from(offsets[0]))).abs() < 1e-9);
        assert_eq!(row.place(-2.0, 3.0, [0.0; 2]), Some([-2.0, 3.0]));
    }

    #[test]
    fn placement_can_leave_the_picture_or_have_no_finite_match() {
        let o = SurfaceOffsets::new(1, 1, vec![[-0.5, 0.5]]).unwrap();
        let [x, y] = o.place(0.5, 0.5, [2.0, 2.0]).unwrap();
        assert!((x - 1.5).abs() < 1e-9 && (y + 0.5).abs() < 1e-9);
        assert_eq!(o.place(f64::MAX, 0.5, [f64::MAX, 0.0]), None);
        // At this scale the point and its offset cancel to 0, so no point maps to 1.
        assert_eq!(SurfaceOffsets::new(1, 1, vec![[0.5, 0.0]]).unwrap().place(1.0, 0.5, [2e16, 0.0]), None);
        assert_eq!(o.place(f64::NAN, 0.5, [0.0; 2]), None);
        assert_eq!(o.place(0.5, 0.5, [0.0, f64::INFINITY]), None);
    }

    #[test]
    fn a_bilinear_cell_can_have_two_matches() {
        // The discrete matches satisfy x + y = 1 and x*y = 0.16.
        let mut found = [false; 2];
        solve_cell([0.0, 1.0], [0.0, 1.0], [0.6, 0.6], [[-1.0, -0.16], [0.0, -0.16], [0.0, -0.16], [1.0, 0.84]], |[x, y]| {
            assert!((x + y - 1.0).abs() < 1e-9 && (x * y - 0.16).abs() < 1e-9);
            found[if x > y { 1 } else { 0 }] = true;
        });
        assert!(found.into_iter().all(|matched| matched));
    }

    #[test]
    fn faint_depth_gives_the_same_offsets_as_opaque_depth() {
        let picture = bump(80);
        let opaque = SurfaceOffsets::from_height(80, 80, &picture).unwrap();
        let faint = SurfaceOffsets::from_height(80, 80, |x, y| {
            let [r, g, b, _] = picture(x, y)?;
            Some([r, g, b, 5e-7])
        })
        .unwrap();
        assert!(largest(&opaque) > 0.05);
        for (a, b) in opaque.offsets().iter().zip(faint.offsets()) {
            assert!((a[0] - b[0]).hypot(a[1] - b[1]) < 1e-6, "{a:?} {b:?}");
        }
    }

    /// Vertical folds move artwork sideways only. A smooth ramp of light has no folds.
    #[test]
    fn folds_move_the_artwork_across_them() {
        let stripes = SurfaceOffsets::from_shading(160, 160, |x, _| gray(0.5 + 0.3 * (x as f32 * 0.2).sin())).unwrap();
        let sum = |axis: usize| stripes.offsets().iter().map(|o| o[axis].abs()).sum::<f32>();
        assert!(sum(0) > 20.0 * sum(1) && largest(&stripes) > 0.05, "{} {} {}", sum(0), sum(1), largest(&stripes));
        let ramp = SurfaceOffsets::from_shading(160, 160, |x, _| gray(0.4 + 0.2 * x as f32 / 160.0)).unwrap();
        let middle = |o: &SurfaceOffsets| o.sample(0.45, 0.5)[0].hypot(o.sample(0.55, 0.5)[0]);
        assert!(middle(&ramp) < 0.2 * f64::from(largest(&stripes)), "{}", middle(&ramp));
    }

    #[test]
    fn a_large_picture_is_reduced_and_thin_ones_are_read() {
        let o = SurfaceOffsets::from_height(1000, 400, |x, _| gray(x as f32 / 1000.0)).unwrap();
        assert!(o.width() <= MAX_GRID_SIDE && o.height() < o.width());
        assert_eq!(o.offsets().len(), o.width() * o.height());
        // Few pixels a cell are still read: a long thin slope moves the artwork along it.
        let thin = SurfaceOffsets::from_height(20_000, 1, |x, _| gray(x as f32 / 20_000.0)).unwrap();
        assert!(thin.sample(0.5, 0.5)[0] > 0.0);
        for (w, h) in [(1, 1), (1, 700), (700, 1), (2, 3)] {
            for o in [
                SurfaceOffsets::from_height(w, h, |x, y| gray(((x + y) % 2) as f32)),
                SurfaceOffsets::from_shading(w, h, |x, y| gray(((x + y) % 2) as f32)),
            ] {
                assert!(o.unwrap().offsets().iter().flatten().all(|v| v.is_finite() && v.abs() <= MAX_OFFSET));
            }
        }
    }

    #[test]
    fn kept_offsets_are_checked_and_reduced() {
        let o = SurfaceOffsets::from_height(150, 100, bump(120)).unwrap();
        assert_eq!(SurfaceOffsets::new(o.width(), o.height(), o.offsets().to_vec()), Ok(o.clone()));
        for (w, h, offsets) in [(0, 1, vec![]), (2, 1, vec![[0.0; 2]]), (MAX_GRID_SIDE + 1, 1, vec![[0.0; 2]; MAX_GRID_SIDE + 1])] {
            assert_eq!(SurfaceOffsets::new(w, h, offsets), Err(ReliefError::BadGrid));
        }
        for bad in [f32::NAN, MAX_OFFSET * 1.01] {
            assert_eq!(SurfaceOffsets::new(1, 1, vec![[0.0, bad]]), Err(ReliefError::BadOffset));
        }
        // A side that does not divide evenly keeps the middle of a ramp in the middle.
        let ramp = SurfaceOffsets::new(192, 5, (0..192 * 5).map(|i| [0.0, 0.2 * (i / 192) as f32 - 0.4]).collect()).unwrap().reduced(48);
        assert!(ramp.height() < 5 && ramp.sample(0.5, 0.5)[1].abs() < 1e-6, "{:?}", ramp.sample(0.5, 0.5));
        let small = o.reduced(48);
        assert!(small.width() <= 48 && small.height() < small.width());
        for (u, v) in [(0.3, 0.5), (0.5, 0.3), (0.6, 0.7)] {
            let (a, b) = (o.sample(u, v), small.sample(u, v));
            assert!((a[0] - b[0]).hypot(a[1] - b[1]) < 0.1 * f64::from(largest(&o)), "{a:?} {b:?}");
        }
        assert_eq!(small.reduced(48), small);
        assert_eq!(small.reduced(0).offsets().len(), 1);
    }

    #[test]
    fn a_picture_one_pixel_over_the_limit_is_refused_before_a_pixel_is_read() {
        let limit = usize::try_from(MAX_PIXELS).unwrap();
        // The first pixel stops the work, so a picture of exactly the limit is not read through.
        assert_eq!(SurfaceOffsets::from_height(limit, 1, |_, _| None), Err(ReliefError::Stopped));
        // Each side is far below the limit; only their product is over it.
        let long = (limit + 1) / 5;
        assert_eq!(long * 5, limit + 1);
        for (w, h) in [(long, 5), (5, long)] {
            let unread = |x: usize, y: usize| -> Option<[f32; 4]> { panic!("read pixel {x}, {y} of {w} x {h}") };
            assert_eq!(SurfaceOffsets::from_height(w, h, unread), Err(ReliefError::TooLarge));
            assert_eq!(SurfaceOffsets::from_shading(w, h, unread), Err(ReliefError::TooLarge));
        }
    }

    #[test]
    fn hostile_pixels_are_left_out() {
        assert_eq!(SurfaceOffsets::from_height(0, 5, |_, _| gray(1.0)), Err(ReliefError::Empty));
        assert_eq!(SurfaceOffsets::from_height(5, 5, |_, _| Some([1.0, 1.0, 1.0, 0.0])), Err(ReliefError::Transparent));
        assert_eq!(SurfaceOffsets::from_shading(usize::MAX, 2, |_, _| gray(1.0)), Err(ReliefError::TooLarge));
        assert_eq!(
            SurfaceOffsets::from_height(5, 5, |x, y| if y < 2 {
                gray(1.0)
            } else {
                assert_eq!((x, y), (0, 2));
                None
            }),
            Err(ReliefError::Stopped)
        );
        // Column 1 of 383 lies on the edge of two of the 192 cells.
        assert_eq!(
            SurfaceOffsets::from_height(383, 1, |x, _| if x < 1 {
                gray(1.0)
            } else {
                assert_eq!(x, 1);
                None
            }),
            Err(ReliefError::Stopped)
        );
        assert_eq!(SurfaceOffsets::from_shading(5, 5, |_, _| gray(f32::NAN)), Err(ReliefError::Transparent));
        let clean = SurfaceOffsets::from_height(60, 60, |x, y| if (x, y) == (30, 30) { Some([0.0; 4]) } else { bump(60)(x, y) }).unwrap();
        let spoiled = SurfaceOffsets::from_height(60, 60, |x, y| if (x, y) == (30, 30) { gray(f32::INFINITY) } else { bump(60)(x, y) }).unwrap();
        assert_eq!(clean, spoiled);
        assert_eq!(clean.sample(f64::NAN, 0.5), [0.0; 2]);
        assert_eq!(clean.sample(-4.0, 0.5), clean.sample(0.0, 0.5));
    }
}
