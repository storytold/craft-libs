//! Multi-dimensional colour lookup tables (ICC CLUTs).
//!
//! Grid layout follows ICC.1: the first input channel varies slowest, output values of one
//! node are stored together. By default, 3-input tables use tetrahedral interpolation (Sakamoto 1980 /
//! Kasson et al. 1995); 4-input tables interpolate linearly along the first input between
//! two tetrahedral evaluations; other input counts use multilinear interpolation.
//! Lab-PCS BToA stages selected by `Profile::pcs_to_device` use trilinear interpolation on
//! their cloned 3-input tables, leaving the stored profile tables unchanged.

use crate::{CmsError, check_len, invalid_arg};

/// Maximum number of input or output channels of a CLUT.
pub const MAX_CHANNELS: usize = 15;

/// Largest number of stored values (nodes × outputs) a table may hold.
pub const MAX_VALUES: usize = 16 * 1024 * 1024;

/// An N-input, M-output colour lookup table with `f32` node values.
///
/// Build one with [`Clut::new`]; evaluate it with the interpolation methods below.
#[derive(Clone, Debug, PartialEq)]
pub struct Clut {
    pub(crate) inputs: usize,
    pub(crate) outputs: usize,
    pub(crate) grid: Vec<usize>,
    pub(crate) data: Vec<f32>,
    strides: Vec<usize>,
    trilinear: bool,
}

impl Clut {
    /// Builds a table from node data: `grid` holds the points per input dimension (1 to
    /// [`MAX_CHANNELS`] dimensions, each ≥ 2, as ICC asks), `data` holds
    /// `outputs` values per node. Refuses inconsistent dimensions with
    /// [`CmsError::InvalidArgument`].
    pub fn new(grid: Vec<usize>, outputs: usize, data: Vec<f32>) -> Result<Self, CmsError> {
        let total = Self::check_dims(&grid, outputs)?;
        if data.len() != total {
            return Err(invalid_arg(format!("CLUT data has {} values, the grid needs {total}", data.len())));
        }
        Ok(Self::from_checked(grid, outputs, data))
    }

    /// Number of values a `grid` × `outputs` table stores, or why it is refused.
    fn check_dims(grid: &[usize], outputs: usize) -> Result<usize, CmsError> {
        if !(1..=MAX_CHANNELS).contains(&grid.len()) || !(1..=MAX_CHANNELS).contains(&outputs) {
            return Err(invalid_arg(format!("CLUT with {} inputs and {outputs} outputs (1 to {MAX_CHANNELS} each)", grid.len())));
        }
        // One point would leave the dimension without effect. Files with one are refused too.
        if let Some(points) = grid.iter().find(|points| **points < 2) {
            return Err(invalid_arg(format!("CLUT grid with {points} points in a dimension, where 2 is the least")));
        }
        grid.iter()
            .try_fold(outputs, |n, g| n.checked_mul(*g))
            .filter(|n| *n <= MAX_VALUES)
            .ok_or_else(|| invalid_arg(format!("CLUT grid {grid:?} × {outputs} exceeds {MAX_VALUES} values")))
    }

    fn from_checked(grid: Vec<usize>, outputs: usize, data: Vec<f32>) -> Self {
        let inputs = grid.len();
        let mut strides = vec![0usize; inputs];
        let mut s = outputs;
        for i in (0..inputs).rev() {
            strides[i] = s;
            s *= grid[i];
        }
        Clut { inputs, outputs, grid, data, strides, trilinear: false }
    }

    /// Select trilinear interpolation for a cloned Lab-PCS BToA table.
    pub(crate) fn use_trilinear(&mut self) {
        self.trilinear = self.inputs == 3;
    }

    /// Number of input channels.
    pub fn inputs(&self) -> usize {
        self.inputs
    }
    /// Number of output channels.
    pub fn outputs(&self) -> usize {
        self.outputs
    }
    /// Grid points per input dimension.
    pub fn grid(&self) -> &[usize] {
        &self.grid
    }
    /// Normalised node values, `outputs` per node, first input varying slowest.
    pub fn data(&self) -> &[f32] {
        &self.data
    }

    /// Number of nodes.
    pub fn nodes(&self) -> usize {
        self.data.len() / self.outputs
    }

    /// Builds a table by sampling `f` at every node (inputs normalised to `[0, 1]`); the
    /// dimensions are checked as in [`Clut::new`].
    pub fn sample(grid: Vec<usize>, outputs: usize, mut f: impl FnMut(&[f32], &mut [f32])) -> Result<Self, CmsError> {
        let total = Self::check_dims(&grid, outputs)?;
        let inputs = grid.len();
        let mut data = vec![0.0f32; total];
        let mut idx = vec![0usize; inputs];
        let mut inp = vec![0.0f32; inputs];
        for (node, out) in data.chunks_exact_mut(outputs).enumerate() {
            let mut rem = node;
            for d in (0..inputs).rev() {
                idx[d] = rem % grid[d];
                rem /= grid[d];
            }
            for d in 0..inputs {
                inp[d] = idx[d] as f32 / (grid[d] - 1) as f32;
            }
            f(&inp, out);
        }
        Ok(Self::from_checked(grid, outputs, data))
    }

    #[inline]
    fn locate(&self, d: usize, v: f32) -> (usize, f32, usize) {
        let n = self.grid[d];
        let p = v.clamp(0.0, 1.0) * (n - 1) as f32;
        let i = (p as usize).min(n - 2);
        (i * self.strides[d], p - i as f32, self.strides[d])
    }

    /// Interpolates at `input` (at least `inputs` values) into `out` (at least `outputs`
    /// values).
    pub fn eval(&self, input: &[f32], out: &mut [f32]) -> Result<(), CmsError> {
        self.check_io(input, out)?;
        self.interp(input, out);
        Ok(())
    }

    fn check_io(&self, input: &[f32], out: &[f32]) -> Result<(), CmsError> {
        check_len("CLUT input", input.len(), self.inputs)?;
        check_len("CLUT output", out.len(), self.outputs)
    }

    /// [`Clut::eval`] for callers that guarantee the slice lengths.
    #[inline]
    pub(crate) fn interp(&self, input: &[f32], out: &mut [f32]) {
        match self.inputs {
            1 => self.eval1(input[0], out),
            3 if self.trilinear => self.multilinear(input, out),
            3 => {
                let (b0, r0, s0) = self.locate(0, input[0]);
                let (b1, r1, s1) = self.locate(1, input[1]);
                let (b2, r2, s2) = self.locate(2, input[2]);
                self.tetra(b0 + b1 + b2, [s0, s1, s2], [r0, r1, r2], out);
            }
            4 => {
                let (b0, r0, s0) = self.locate(0, input[0]);
                let (b1, r1, s1) = self.locate(1, input[1]);
                let (b2, r2, s2) = self.locate(2, input[2]);
                let (b3, r3, s3) = self.locate(3, input[3]);
                let base = b0 + b1 + b2 + b3;
                let mut lo = [0.0f32; MAX_CHANNELS];
                self.tetra(base, [s1, s2, s3], [r1, r2, r3], &mut lo[..self.outputs]);
                if r0 > 0.0 {
                    let mut hi = [0.0f32; MAX_CHANNELS];
                    self.tetra(base + s0, [s1, s2, s3], [r1, r2, r3], &mut hi[..self.outputs]);
                    for (o, (l, h)) in out.iter_mut().zip(lo.iter().zip(&hi)) {
                        *o = l + (h - l) * r0;
                    }
                } else {
                    out[..self.outputs].copy_from_slice(&lo[..self.outputs]);
                }
            }
            _ => self.multilinear(input, out),
        }
    }

    fn eval1(&self, v: f32, out: &mut [f32]) {
        let (b, r, s) = self.locate(0, v);
        for (k, o) in out.iter_mut().enumerate().take(self.outputs) {
            let a = self.data[b + k];
            let c = self.data[b + s + k];
            *o = a + (c - a) * r;
        }
    }

    /// Tetrahedral interpolation inside one cube of three dimensions.
    #[inline]
    fn tetra(&self, base: usize, s: [usize; 3], r: [f32; 3], out: &mut [f32]) {
        let d = &self.data;
        let [rx, ry, rz] = r;
        let [sx, sy, sz] = s;
        let c000 = base;
        let c100 = base + sx;
        let c010 = base + sy;
        let c001 = base + sz;
        let c110 = base + sx + sy;
        let c101 = base + sx + sz;
        let c011 = base + sy + sz;
        let c111 = base + sx + sy + sz;
        // Pick the tetrahedron containing (rx, ry, rz) and the path through the cube corners.
        let (p1, p2, p3, w1, w2, w3) = if rx >= ry {
            if ry >= rz {
                (c100, c110, c111, rx, ry, rz)
            } else if rx >= rz {
                (c100, c101, c111, rx, rz, ry)
            } else {
                (c001, c101, c111, rz, rx, ry)
            }
        } else if rx >= rz {
            (c010, c110, c111, ry, rx, rz)
        } else if ry >= rz {
            (c010, c011, c111, ry, rz, rx)
        } else {
            (c001, c011, c111, rz, ry, rx)
        };
        for (k, o) in out.iter_mut().enumerate().take(self.outputs) {
            let v0 = d[c000 + k];
            let v1 = d[p1 + k];
            let v2 = d[p2 + k];
            let v3 = d[p3 + k];
            *o = v0 + (v1 - v0) * w1 + (v2 - v1) * w2 + (v3 - v2) * w3;
        }
    }

    /// Trilinear interpolation (3 inputs), kept as a reference for accuracy comparisons.
    pub fn eval_trilinear(&self, input: &[f32], out: &mut [f32]) -> Result<(), CmsError> {
        if self.inputs != 3 {
            return Err(invalid_arg(format!("trilinear interpolation of a {}-input CLUT", self.inputs)));
        }
        self.eval_multilinear(input, out)
    }

    /// Multilinear interpolation over all 2^n cube corners.
    pub fn eval_multilinear(&self, input: &[f32], out: &mut [f32]) -> Result<(), CmsError> {
        self.check_io(input, out)?;
        self.multilinear(input, out);
        Ok(())
    }

    fn multilinear(&self, input: &[f32], out: &mut [f32]) {
        // Only dimensions that sit above a grid point spread over corners. An input on one takes
        // it with weight 1, so a table of many such dimensions costs no more than the others. On
        // the last grid point it is the upper corner, and still costs both.
        let mut base = 0usize;
        let mut r = [0.0f32; MAX_CHANNELS];
        let mut s = [0usize; MAX_CHANNELS];
        let mut n = 0;
        for (d, &v) in input.iter().enumerate().take(self.inputs) {
            let (b, rr, ss) = self.locate(d, v);
            base += b;
            // `!= 0.0` keeps a NaN fraction, so a NaN input still gives a NaN result.
            if rr != 0.0 {
                r[n] = rr;
                s[n] = ss;
                n += 1;
            }
        }
        let o = self.outputs;
        out[..o].iter_mut().for_each(|v| *v = 0.0);
        for corner in 0..(1usize << n) {
            let mut w = 1.0f32;
            let mut off = base;
            for d in 0..n {
                if corner & (1 << d) != 0 {
                    w *= r[d];
                    off += s[d];
                } else {
                    w *= 1.0 - r[d];
                }
            }
            if w == 0.0 {
                continue;
            }
            for (k, v) in out[..o].iter_mut().enumerate() {
                *v += w * self.data[off + k];
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dimensions_on_a_node_do_not_change_the_result() {
        // Axes 1 and 3 are always on a node, the first, a middle or the last one; axes 0, 2, 4
        // vary. The answer is the function sampled, which is linear in each.
        let f = |p: &[f32], o: &mut [f32]| o[0] = 0.25 * p[0] + 0.0625 * p[1] + 0.5 * p[2] + 0.03125 * p[3] + 0.125 * p[4];
        let c = Clut::sample(vec![3, 3, 4, 2, 5], 1, f).unwrap();
        let mut got = [0.0];
        for p in [[0.2f32, 0.0, 0.7, 1.0, 0.4], [1.0, 0.5, 0.0, 0.0, 1.0], [0.5, 1.0, 0.5, 1.0, 0.5]] {
            c.eval_multilinear(&p, &mut got).unwrap();
            let mut want = [0.0];
            f(&p, &mut want);
            let [want] = want;
            assert!((got[0] - want).abs() < 1e-5, "got {} want {want}", got[0]);
        }
    }

    /// #10801: files with one are refused, so a profile made with it could not be read back.
    #[test]
    fn a_dimension_of_fewer_than_two_points_is_refused() {
        for (grid, made) in [(vec![2, 2], true), (vec![2, 1], false), (vec![1, 2], false), (vec![0, 2], false)] {
            let data = vec![0.0; grid.iter().product()];
            assert_eq!(Clut::new(grid.clone(), 1, data).is_ok(), made, "{grid:?}");
            assert_eq!(Clut::sample(grid.clone(), 1, |_, _| {}).is_ok(), made, "{grid:?}");
        }
    }
}
