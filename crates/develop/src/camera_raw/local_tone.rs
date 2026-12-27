//! Shadows and Highlights as a local Laplacian filter.
//!
//! Adobe has said Camera Raw's process version 2012 rests on local Laplacian filters (S. Paris,
//! S. W. Hasinoff, J. Kautz, *Local Laplacian Filters: Edge-aware Image Processing with a
//! Laplacian Pyramid*, SIGGRAPH 2011). This follows that paper, in its fast form (M. Aubry et
//! al., *Fast Local Laplacian Filters*, ACM TOG 2014: the remapping sampled at a few reference
//! values, each pyramid coefficient interpolated between them), on the log2 luminance:
//!
//! - **Shadows** raises pixels darker than their surroundings, by an amount set by their own and
//!   their surroundings' place in the image's range (1st to 99th percentile); **Highlights**
//!   pulls pixels brighter than their surroundings toward them. Differences under a threshold
//!   are left alone, so fine detail stays.
//! - Shadows then keeps the image's 99th percentile, Highlights its 1st (Photoshop keeps the
//!   brightest content under Shadows and the darkest under Highlights).
//! - A uniform image is unchanged, edges keep no halo, and the result does not depend on the
//!   image size.
//!
//! The strengths were fitted to Photoshop 25.4's Camera Raw Filter on ten public-domain photos
//! (black-box measurements, no Adobe code or data). It is an approximation: on those photos the
//! mean error against Photoshop is 2.8–9.4 levels (of 255) where the previous heuristic's was
//! 3.7–14.3.

use super::util::{par_map, par_rows};
use super::{Encoding, luma, quantile_rank};

/// Spacing of the fast filter's reference values in stops. Its remapping changes within about
/// half a stop, and coefficients interpolated across wider gaps show as contour lines on smooth
/// gradients (12 references over a whole raw's range left visible steps; at an eighth of a stop a
/// ramp's slope varies by under a third, as the remapping itself makes it).
pub const REF_STEP: f32 = 0.125;
/// Most reference values one filter uses.
pub const MAX_REFS: usize = 96;
/// The lowest reference sits at this quantile of the log luminance: the deepest 0.1 % (noise down
/// to the floor) share it instead of stretching the spacing.
pub const REF_LOW_QUANTILE: f32 = 0.001;
/// The filter works on `log2(luminance + LOG_FLOOR)`.
pub const LOG_FLOOR: f32 = 1.0 / 65536.0;
/// The filter runs on a copy at most this many pixels across; the change it makes is brought back
/// to full size by a guided upsampling, so a preview and the full image agree.
pub const WORK_SIDE: usize = 1600;
/// The image range the strengths are placed in: these quantiles of the log luminance averaged
/// over cells of a copy at most [`RANGE_SIDE`] pixels across.
pub const RANGE_QUANTILES: [f32; 2] = [0.01, 0.99];
/// See [`RANGE_QUANTILES`].
pub const RANGE_SIDE: usize = 256;
/// Knots of the strength curves over the surroundings' place in the image range (0 … 1).
pub const KNOTS: usize = 5;

/// Shadows: how far a pixel darker than its surroundings rises, in stops per unit slider, as
/// a function of its own place in the image range (`own`) times a factor of its surroundings'
/// place (`around`); it rises fully once it is `sigma` stops below them. The lift depends on
/// the pixel's tone, not on the size of the difference, so it is the same at every pyramid
/// level and a big edge keeps no halo. Lowering (negative values) is `down` times as strong.
const SHADOWS: Lift = Lift { own: [-0.017, 0.466, 0.886, 1.221, -0.081], around: [4.566, 4.067, 1.088, 0.149, 0.878], sigma: 0.571, down: 0.808 };
const HIGHLIGHTS: Side = Side { pull: [0.179, 0.141, 0.196, 0.629, 2.07], push: [0.156, 0.08, 0.175, 0.049, 1.261], sigma: 0.05 };

/// See [`SHADOWS`].
struct Lift {
    own: [f32; KNOTS],
    around: [f32; KNOTS],
    sigma: f32,
    down: f32,
}

/// Highlights: strengths per unit slider over the surroundings' place in the image range, for
/// lowering (`pull`, toward the surroundings) and raising (`push`), and the detail threshold in
/// stops.
struct Side {
    pull: [f32; KNOTS],
    push: [f32; KNOTS],
    sigma: f32,
}

/// Which remapping a [`TonePass`] uses.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ToneKind {
    /// Pixels brighter than their surroundings move toward them (or away, for positive values)
    /// by the part of the difference past `sigma`.
    Highlights,
    /// Pixels darker than their surroundings rise (or sink) by an amount set by their own and
    /// their surroundings' place in the image range.
    Shadows,
}

/// One pass of the filter resolved for a slider value: everything its remapping reads.
#[derive(Clone, Debug, PartialEq)]
pub struct TonePass {
    pub kind: ToneKind,
    /// Highlights: the slider / 100. Shadows: its strength (the slider / 100, times `down` when
    /// negative).
    pub amount: f32,
    /// Highlights: the strengths for the slider's direction, then an unused row. Shadows: the
    /// curves over the pixel's own (`own`) and its surroundings' (`around`) place.
    pub knots: [[f32; KNOTS]; 2],
    /// The detail threshold in stops.
    pub sigma: f32,
    /// The quantile of the log luminance the pass puts back where it was.
    pub keep: f32,
}

/// Shadows and Highlights resolved: Highlights runs first, then Shadows on its result.
#[derive(Clone, Debug, PartialEq)]
pub struct LocalTone {
    pub passes: Vec<TonePass>,
}

impl LocalTone {
    /// The passes for the sliders (−100 … 100); `None` when both are 0.
    pub fn new(shadows: f32, highlights: f32) -> Option<Self> {
        let mut passes = Vec::new();
        if highlights != 0.0 {
            let amount = highlights.clamp(-100.0, 100.0) / 100.0;
            let strengths = if amount < 0.0 { HIGHLIGHTS.pull } else { HIGHLIGHTS.push };
            // Then the darkest content is put back where it was.
            passes.push(TonePass { kind: ToneKind::Highlights, amount, knots: [strengths, [0.0; KNOTS]], sigma: HIGHLIGHTS.sigma, keep: 0.01 });
        }
        if shadows != 0.0 {
            let amount = shadows.clamp(-100.0, 100.0) / 100.0;
            let k = if amount > 0.0 { amount } else { amount * SHADOWS.down };
            // Keep the brightest content.
            passes.push(TonePass { kind: ToneKind::Shadows, amount: k, knots: [SHADOWS.own, SHADOWS.around], sigma: SHADOWS.sigma, keep: 0.99 });
        }
        (!passes.is_empty()).then_some(LocalTone { passes })
    }
}

impl TonePass {
    /// The remapping of log luminance `x` around the reference `g`, in an image range that
    /// starts at `lo` and is `span` stops wide.
    pub fn remap(&self, x: f32, g: f32, lo: f32, span: f32) -> f32 {
        let k = self.around((g - lo) / span);
        match self.kind {
            ToneKind::Highlights => self.pull(x, g, k),
            ToneKind::Shadows => self.raise(x, g, self.lift_of(x, lo, span), k),
        }
    }

    /// [`Self::remap`] of every value of `u`, with what one reference shares worked out once.
    /// `lift` is [`Self::lift`] of `u`.
    fn remap_all(&self, u: &[f32], lift: &[f32], g: f32, lo: f32, span: f32) -> Vec<f32> {
        let k = self.around((g - lo) / span);
        match self.kind {
            ToneKind::Highlights => u.iter().map(|&x| self.pull(x, g, k)).collect(),
            ToneKind::Shadows => u.iter().zip(lift).map(|(&x, &lift)| self.raise(x, g, lift, k)).collect(),
        }
    }

    /// The strength set by the reference's place in the image range.
    fn around(&self, place: f32) -> f32 {
        match self.kind {
            ToneKind::Highlights => knot(place, &self.knots[0]) * self.amount,
            ToneKind::Shadows => knot(place, &self.knots[1]),
        }
    }

    /// The Highlights remapping of `x` around `g`; `k` is [`Self::around`].
    fn pull(&self, x: f32, g: f32, k: f32) -> f32 {
        if x > g { x + k * excess(x - g, self.sigma) } else { x }
    }

    /// The Shadows remapping of `x` around `g`; `lift` is [`Self::lift_of`] `x`, `k` is
    /// [`Self::around`]. Without a branch, so the compiler can take several pixels at once.
    fn raise(&self, x: f32, g: f32, lift: f32, k: f32) -> f32 {
        let below = ((g - x) / self.sigma).clamp(0.0, 1.0);
        x + lift * k * (below * below * (3.0 - 2.0 * below))
    }

    /// The part of the Shadows remapping of `x` that is the same around every reference.
    fn lift_of(&self, x: f32, lo: f32, span: f32) -> f32 {
        self.amount * knot((x - lo) / span, &self.knots[0])
    }

    /// [`Self::lift_of`] every value of `u` (empty for Highlights, which has none).
    fn lift(&self, u: &[f32], lo: f32, span: f32) -> Vec<f32> {
        match self.kind {
            ToneKind::Highlights => Vec::new(),
            ToneKind::Shadows => u.iter().map(|&x| self.lift_of(x, lo, span)).collect(),
        }
    }

    /// The pass on the log luminance `u`: the filter, then the kept quantile put back.
    fn run(&self, u: &Plane) -> Plane {
        let (lo, hi) = range(u);
        let span = (hi - lo).max(1.0);
        let lift = self.lift(&u.v, lo, span);
        let o = llf(u, |g| self.remap_all(&u.v, &lift, g, lo, span));
        let shift = quantile(&u.v, self.keep) - quantile(&o.v, self.keep);
        Plane { w: o.w, h: o.h, v: o.v.iter().map(|v| v + shift).collect() }
    }
}

/// One channel, `w × h`.
struct Plane {
    w: usize,
    h: usize,
    v: Vec<f32>,
}

/// Mirrors `i` into `0..n` (the edge sample is not repeated).
fn mirror(i: isize, n: usize) -> usize {
    let n = n as isize;
    if n == 1 {
        return 0;
    }
    let p = 2 * (n - 1);
    let m = i.rem_euclid(p);
    (if m >= n { p - m } else { m }) as usize
}

/// The pyramid's binomial kernel.
pub const TAPS: [f32; 5] = [1.0 / 16.0, 4.0 / 16.0, 6.0 / 16.0, 4.0 / 16.0, 1.0 / 16.0];

/// Planes smaller than this run their rows on one thread: the filter builds a whole pyramid per
/// reference (up to 96), and splitting its small levels into one-row tasks cost more in rayon's
/// scheduling than the rows themselves (a fifth of a Shadows render on 36 MP, measured).
const PAR_MIN: usize = 1 << 15;

/// [`par_rows`] for a plane, on one thread when it is small (see [`PAR_MIN`]).
fn rows(buf: &mut [f32], w: usize, f: impl Fn(usize, &mut [f32]) + Sync + Send) {
    if buf.len() < PAR_MIN {
        buf.chunks_mut(w.max(1)).enumerate().for_each(|(y, row)| f(y, row));
    } else {
        par_rows(buf, w, 1, f);
    }
}

/// The binomial 5-tap blur, sampled every `step` pixels from 0 (1 = full resolution).
fn blur_step(p: &Plane, step: usize) -> Plane {
    let (w2, h2) = (p.w.div_ceil(step), p.h.div_ceil(step));
    // Columns first at the kept rows, then rows at the kept columns. Each sum adds the same terms
    // in the same order as a `mirror` per tap would, so the result is bit for bit the same; the
    // source rows are found once per row and the columns mirrored only near the edges.
    let mut tmp = vec![0.0f32; p.w * h2];
    rows(&mut tmp, p.w, |y2, row| {
        let y = (y2 * step) as isize;
        let src: [&[f32]; 5] = std::array::from_fn(|k| {
            let r = mirror(y + k as isize - 2, p.h);
            &p.v[r * p.w..(r + 1) * p.w]
        });
        for (x, o) in row.iter_mut().enumerate() {
            *o = (0..5).map(|k| TAPS[k] * src[k][x]).sum();
        }
    });
    let mut out = vec![0.0f32; w2 * h2];
    rows(&mut out, w2, |y2, row| {
        let src = &tmp[y2 * p.w..(y2 + 1) * p.w];
        for (x2, o) in row.iter_mut().enumerate() {
            let x = x2 * step;
            *o = if x >= 2 && x + 2 < p.w {
                let s = &src[x - 2..x + 3];
                (0..5).map(|k| TAPS[k] * s[k]).sum()
            } else {
                (0..5).map(|k| TAPS[k] * src[mirror(x as isize + k as isize - 2, p.w)]).sum()
            };
        }
    });
    Plane { w: w2, h: h2, v: out }
}

/// The next coarser level.
fn down(p: &Plane) -> Plane {
    blur_step(p, 2)
}

/// `p` brought up to `w × h`: zeros between samples, then the blur times four.
///
/// Three samples in four are zero, so their taps are skipped instead of blurring a zero-filled
/// plane: the nonzero terms are added in the same order (skipping `+0.0` terms changes at most the
/// sign of a zero, and the filter only adds and exponentiates these values).
fn up(p: &Plane, w: usize, h: usize) -> Plane {
    let (lh, lw) = (p.h.min(h.div_ceil(2)), p.w.min(w.div_ceil(2)));
    // The source sample behind index `i` of a zero-stuffed axis of length `n` holding `lim` samples.
    let src = |i: isize, n: usize, lim: usize| {
        let m = mirror(i, n);
        (m.is_multiple_of(2) && m / 2 < lim).then_some(m / 2)
    };
    // Columns first, only at the even columns (the odd ones are all zero).
    let mut tmp = vec![0.0f32; lw * h];
    if lw > 0 {
        rows(&mut tmp, lw, |y, row| {
            let taps: [Option<&[f32]>; 5] = std::array::from_fn(|k| src(y as isize + k as isize - 2, h, lh).map(|r| &p.v[r * p.w..r * p.w + lw]));
            for (j, o) in row.iter_mut().enumerate() {
                *o = (0..5).filter_map(|k| taps[k].map(|s| TAPS[k] * (s[j] * 4.0))).sum();
            }
        });
    }
    let mut out = vec![0.0f32; w * h];
    rows(&mut out, w, |y, row| {
        let t = &tmp[y * lw..(y + 1) * lw];
        for (x, o) in row.iter_mut().enumerate() {
            *o = if x >= 2 && x + 2 < w {
                // Away from the edges no tap mirrors.
                (0..5)
                    .filter_map(|k| {
                        let i = x + k - 2;
                        (i.is_multiple_of(2) && i / 2 < lw).then(|| TAPS[k] * t[i / 2])
                    })
                    .sum()
            } else {
                (0..5).filter_map(|k| src(x as isize + k as isize - 2, w, lw).map(|j| TAPS[k] * t[j])).sum()
            };
        }
    });
    Plane { w, h, v: out }
}

/// The source rows of [`up`]`(p, w, h)` at output row `y`, one per tap (`None` where the
/// zero-stuffed row is all zeros).
fn up_rows(p: &Plane, h: usize, y: usize) -> [Option<usize>; 5] {
    let lh = p.h.min(h.div_ceil(2));
    std::array::from_fn(|k| {
        let m = mirror(y as isize + k as isize - 2, h);
        (m.is_multiple_of(2) && m / 2 < lh).then_some(m / 2)
    })
}

/// One sample of [`up`]`(p, w, h)`: column `x` of the output row whose [`up_rows`] are `rows`.
/// It adds the same terms in the same order as `up`, so it gives the same bits.
fn up_at(p: &Plane, w: usize, rows: &[Option<usize>; 5], x: usize) -> f32 {
    let lw = p.w.min(w.div_ceil(2));
    let col = |j: usize| -> f32 { (0..5).filter_map(|k| rows[k].map(|r| TAPS[k] * (p.v[r * p.w + j] * 4.0))).sum() };
    if x >= 2 && x + 2 < w {
        // Away from the edges no tap mirrors.
        (0..5)
            .filter_map(|k| {
                let i = x + k - 2;
                (i.is_multiple_of(2) && i / 2 < lw).then(|| TAPS[k] * col(i / 2))
            })
            .sum()
    } else {
        (0..5)
            .filter_map(|k| {
                let m = mirror(x as isize + k as isize - 2, w);
                (m.is_multiple_of(2) && m / 2 < lw).then(|| TAPS[k] * col(m / 2))
            })
            .sum()
    }
}

/// Levels down to about 2 pixels on the short side.
fn depth(w: usize, h: usize) -> usize {
    let mut s = w.min(h);
    let mut n = 1;
    while s > 2 {
        s = s.div_ceil(2);
        n += 1;
    }
    n
}

fn gaussian(p: Plane, n: usize) -> Vec<Plane> {
    let mut g = vec![p];
    for _ in 1..n {
        let next = down(&g[g.len() - 1]);
        g.push(next);
    }
    g
}

/// References whose pyramids are built side by side and held together (up to 14 MB each). One on
/// wasm32, where [`par_map`] builds them one after another and holding more would only take memory.
const BATCH: usize = if cfg!(target_arch = "wasm32") { 1 } else { 8 };
/// Neighbouring pixels tested together for whether a reference reaches any of them.
const RUN: usize = 16;

/// The local Laplacian filter of `u`, where `remap(reference)` is `u` remapped around it; the
/// coarsest level is kept.
fn llf(u: &Plane, remap: impl Fn(f32) -> Vec<f32> + Sync) -> Plane {
    let n = depth(u.w, u.h);
    let g = gaussian(Plane { w: u.w, h: u.h, v: u.v.clone() }, n);
    // References span the image's tones (see `REF_LOW_QUANTILE`).
    let hi = u.v.iter().fold(f32::NEG_INFINITY, |a, &v| a.max(v));
    let lo = quantile(&u.v, REF_LOW_QUANTILE).min(hi);
    if hi - lo <= 1e-6 || (hi - lo).is_nan() {
        return Plane { w: u.w, h: u.h, v: u.v.clone() };
    }
    let refs = (((hi - lo) / REF_STEP).ceil() as usize + 1).clamp(2, MAX_REFS);
    let step = (hi - lo) / (refs - 1) as f32;
    let mut lap: Vec<Vec<f32>> = g[..n - 1].iter().map(|p| vec![0.0; p.v.len()]).collect();
    for start in (0..refs).step_by(BATCH) {
        let pyramids = par_map(BATCH.min(refs - start), |k| {
            let r = lo + step * (start + k) as f32;
            (r, gaussian(Plane { w: u.w, h: u.h, v: remap(r) }, n))
        });
        for l in 0..n - 1 {
            let (gl, lw, lh) = (&g[l].v, g[l].w, g[l].h);
            rows(&mut lap[l], lw, |y, row| {
                let tones = &gl[y * lw..(y + 1) * lw];
                for (r, gr) in &pyramids {
                    let (fine, coarse) = (&gr[l].v[y * lw..(y + 1) * lw], &gr[l + 1]);
                    let taps = up_rows(coarse, lh, y);
                    let off = |t: f32| (t.clamp(lo, hi) - r).abs();
                    for (i, (out, tones)) in row.chunks_mut(RUN).zip(tones.chunks(RUN)).enumerate() {
                        // No early exit, so the compiler can test several pixels at once.
                        if !tones.iter().fold(false, |any, t| any | (off(*t) < step)) {
                            continue;
                        }
                        for (x, (o, t)) in (i * RUN..).zip(out.iter_mut().zip(tones)) {
                            let wgt = (1.0 - off(*t) / step).max(0.0);
                            if wgt > 0.0 {
                                *o += wgt * (fine[x] - up_at(coarse, lw, &taps, x));
                            }
                        }
                    }
                }
            });
        }
    }
    let mut o = Plane { w: g[n - 1].w, h: g[n - 1].h, v: g[n - 1].v.clone() };
    for l in (0..n - 1).rev() {
        let mut next = up(&o, g[l].w, g[l].h);
        for (a, b) in next.v.iter_mut().zip(&lap[l]) {
            *a += b;
        }
        o = next;
    }
    o
}

/// The `q` quantile (0 … 1) of `v`.
fn quantile(v: &[f32], q: f32) -> f32 {
    let mut s = v.to_vec();
    // Selecting the one element is linear, a full sort is not (5 sorts of the work copy were a
    // fifteenth of a render). `total_cmp` ties are bit-identical, so it is the sorted element.
    let i = quantile_rank(s.len(), q);
    *s.select_nth_unstable_by(i, f32::total_cmp).1
}

/// The image range: [`RANGE_QUANTILES`] of the log luminance on a copy at most [`RANGE_SIDE`]
/// pixels across.
fn range(u: &Plane) -> (f32, f32) {
    let f = u.w.max(u.h).div_ceil(RANGE_SIDE).max(1);
    let (sw, sh) = (u.w.div_ceil(f), u.h.div_ceil(f));
    let mut sum = vec![(0.0f64, 0u32); sw * sh];
    for y in 0..u.h {
        for x in 0..u.w {
            let c = &mut sum[(y / f) * sw + x / f];
            c.0 += f64::from(u.v[y * u.w + x]);
            c.1 += 1;
        }
    }
    let cells: Vec<f32> = sum.iter().filter(|c| c.1 > 0).map(|c| (c.0 / f64::from(c.1)) as f32).collect();
    (quantile(&cells, RANGE_QUANTILES[0]), quantile(&cells, RANGE_QUANTILES[1]))
}

/// `d` past the detail threshold: about 0 below `sigma`, `d − sigma` well above it.
fn excess(d: f32, sigma: f32) -> f32 {
    if sigma > 0.0 && d > 10.0 * sigma {
        // There the hyperbolic tangent is 1 in `f32`.
        return d - sigma;
    }
    d - sigma * (d / sigma).tanh()
}

fn knot(t: f32, k: &[f32; KNOTS]) -> f32 {
    let x = t.clamp(0.0, 1.0) * (KNOTS - 1) as f32;
    let i = (x as usize).min(KNOTS - 2);
    k[i] + (k[i + 1] - k[i]) * (x - i as f32)
}

fn log_luma(q: &[f32; 4], enc: Encoding) -> f32 {
    (luma([0, 1, 2].map(|c| enc.decode(q[c]))).max(0.0) + LOG_FLOOR).log2()
}

/// Source log luminance averaged over frame-aligned `f × f` blocks.
fn shrink(w: usize, h: usize, f: usize, sample: impl Fn(usize, usize) -> f32 + Sync) -> Plane {
    let (sw, sh) = (w.div_ceil(f), h.div_ceil(f));
    let mut v = vec![0.0f32; sw * sh];
    par_rows(&mut v, sw, 1, |y, row| {
        for (x, o) in row.iter_mut().enumerate() {
            let (x0, y0) = (x * f, y * f);
            let (x1, y1) = ((x0 + f).min(w), (y0 + f).min(h));
            let mut s = 0.0f64;
            for yy in y0..y1 {
                for xx in x0..x1 {
                    s += f64::from(sample(xx, yy));
                }
            }
            *o = (s / ((x1 - x0) * (y1 - y0)) as f64) as f32;
        }
    });
    Plane { w: sw, h: sh, v }
}

struct GuidedChange {
    size: [usize; 2],
    scale: [f32; 2],
    slope: Vec<f32>,
    offset: Vec<f32>,
}

impl GuidedChange {
    fn at(&self, x: usize, y: usize, log_luma: f32) -> f32 {
        let [sw, sh] = self.size;
        let sx = (x as f32 + 0.5) * self.scale[0] - 0.5;
        let sy = (y as f32 + 0.5) * self.scale[1] - 0.5;
        let a = super::util::bilinear(&self.slope, sw, sh, 1, 0, sx, sy);
        let b = super::util::bilinear(&self.offset, sw, sh, 1, 0, sx, sy);
        a * log_luma + b
    }
}

/// Fit the change against log luminance on the small copy for guided interpolation at frame
/// coordinates (K. He and J. Sun, *Fast Guided Filter*, 2015).
fn guided_change(small: &Plane, d: &[f32], frame_size: [usize; 2]) -> GuidedChange {
    let (sw, sh) = (small.w, small.h);
    let r = 2;
    let eps = 0.01;
    let mean = |v: &[f32]| super::box_mean(v, sw, sh, r);
    let ud: Vec<f32> = small.v.iter().zip(d).map(|(a, b)| a * b).collect();
    let uu: Vec<f32> = small.v.iter().map(|a| a * a).collect();
    let (mu, md, mud, muu) = (mean(&small.v), mean(d), mean(&ud), mean(&uu));
    let a: Vec<f32> = (0..sw * sh).map(|i| super::guided_slope(muu[i] - mu[i] * mu[i], mud[i] - mu[i] * md[i], eps)).collect();
    let b: Vec<f32> = (0..sw * sh).map(|i| md[i] - a[i] * mu[i]).collect();
    GuidedChange { size: [sw, sh], scale: [sw as f32 / frame_size[0] as f32, sh as f32 / frame_size[1] as f32], slope: mean(&a), offset: mean(&b) }
}

enum ToneChange {
    Direct(Vec<f32>),
    Guided(GuidedChange),
}

pub(super) struct PreparedLocalTone {
    frame_size: [usize; 2],
    change: ToneChange,
    enc: Encoding,
}

impl PreparedLocalTone {
    pub(super) fn measure(
        px: &[[f32; 4]],
        frame_size: [usize; 2],
        tone: &LocalTone,
        enc: Encoding,
        map: impl Fn(usize, usize, [f32; 4]) -> [f32; 4] + Sync,
    ) -> Option<Self> {
        let [w, h] = frame_size;
        if w < 2 || h < 2 {
            return None;
        }
        let f = w.max(h).div_ceil(WORK_SIDE);
        let sample = |x, y| log_luma(&map(x, y, px[y * w + x]), enc);
        let small = if f == 1 {
            let sample = &sample;
            Plane { w, h, v: (0..h).flat_map(|y| (0..w).map(move |x| sample(x, y))).collect() }
        } else {
            shrink(w, h, f, sample)
        };
        Some(Self::from_plane(&small, frame_size, tone, enc, f))
    }

    fn from_plane(small: &Plane, frame_size: [usize; 2], tone: &LocalTone, enc: Encoding, factor: usize) -> Self {
        let mut o = Plane { w: small.w, h: small.h, v: small.v.clone() };
        for pass in &tone.passes {
            o = pass.run(&o);
        }
        for (value, before) in o.v.iter_mut().zip(&small.v) {
            *value -= before;
        }
        let change = if factor == 1 { ToneChange::Direct(o.v) } else { ToneChange::Guided(guided_change(small, &o.v, frame_size)) };
        Self { frame_size, change, enc }
    }

    fn apply_at(&self, q: &mut [f32; 4], x: usize, y: usize, log: impl FnOnce(&[f32; 4]) -> f32) {
        let change = match &self.change {
            ToneChange::Direct(d) => d[y * self.frame_size[0] + x],
            ToneChange::Guided(d) => d.at(x, y, log(q)),
        };
        let gain = change.exp2();
        for channel in &mut q[..3] {
            *channel = self.enc.encode(self.enc.decode(*channel) * gain);
        }
    }

    pub(super) fn apply_pixel(&self, q: &mut [f32; 4], x: usize, y: usize) {
        self.apply_at(q, x, y, |pixel| log_luma(pixel, self.enc));
    }

    pub(super) fn apply(&self, px: &mut [[f32; 4]], w: usize, origin: [usize; 2]) {
        par_rows(px, w, 1, |y, row| {
            for (x, q) in row.iter_mut().enumerate() {
                self.apply_pixel(q, origin[0] + x, origin[1] + y);
            }
        });
    }
}

/// Applies Shadows and Highlights (−100 … 100) to straight RGBA pixels encoded with `enc`.
pub(crate) fn apply(px: &mut [[f32; 4]], w: usize, h: usize, shadows: f32, highlights: f32, enc: Encoding) {
    let Some(tone) = LocalTone::new(shadows, highlights) else { return };
    if w < 2 || h < 2 {
        return;
    }
    let full = Plane { w, h, v: px.iter().map(|q| log_luma(q, enc)).collect() };
    let factor = w.max(h).div_ceil(WORK_SIDE);
    let small;
    let working = if factor == 1 {
        &full
    } else {
        small = shrink(w, h, factor, |x, y| full.v[y * w + x]);
        &small
    };
    let prepared = PreparedLocalTone::from_plane(working, [w, h], &tone, enc, factor);
    par_rows(px, w, 1, |y, row| {
        for (x, q) in row.iter_mut().enumerate() {
            prepared.apply_at(q, x, y, |_| full.v[y * w + x]);
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    const SRGB: Encoding = Encoding(0.0);

    /// The plain blur: a `mirror` per tap over the whole plane, the reference for [`blur_step`].
    fn blur_step_reference(p: &Plane, step: usize) -> Plane {
        let (w2, h2) = (p.w.div_ceil(step), p.h.div_ceil(step));
        let mut tmp = vec![0.0f32; p.w * h2];
        for y2 in 0..h2 {
            for x in 0..p.w {
                tmp[y2 * p.w + x] = (0..5).map(|k| TAPS[k] * p.v[mirror((y2 * step) as isize + k as isize - 2, p.h) * p.w + x]).sum();
            }
        }
        let mut out = vec![0.0f32; w2 * h2];
        for y2 in 0..h2 {
            for x2 in 0..w2 {
                out[y2 * w2 + x2] = (0..5).map(|k| TAPS[k] * tmp[y2 * p.w + mirror((x2 * step) as isize + k as isize - 2, p.w)]).sum();
            }
        }
        Plane { w: w2, h: h2, v: out }
    }

    /// The plain upsampling: a zero-stuffed plane blurred whole, the reference for [`up`].
    fn up_reference(p: &Plane, w: usize, h: usize) -> Plane {
        let mut z = Plane { w, h, v: vec![0.0; w * h] };
        for y in 0..p.h.min(h.div_ceil(2)) {
            for x in 0..p.w.min(w.div_ceil(2)) {
                z.v[2 * y * w + 2 * x] = p.v[y * p.w + x] * 4.0;
            }
        }
        blur_step_reference(&z, 1)
    }

    fn noise_plane(w: usize, h: usize, seed: u32) -> Plane {
        let mut s = seed.wrapping_mul(2_654_435_761).max(1);
        let v = (0..w * h)
            .map(|_| {
                s ^= s << 13;
                s ^= s >> 17;
                s ^= s << 5;
                (s % 20_000) as f32 / 1000.0 - 16.0
            })
            .collect();
        Plane { w, h, v }
    }

    #[test]
    fn the_fast_pyramid_matches_the_plain_one_exactly() {
        // Odd, even, tiny and large-enough-to-run-in-parallel sizes, as the pyramid's levels are.
        for (i, (w, h)) in [(1, 1), (1, 7), (2, 2), (3, 5), (5, 3), (8, 6), (37, 23), (64, 64), (301, 211)].into_iter().enumerate() {
            let p = noise_plane(w, h, i as u32 + 1);
            for step in [1, 2] {
                assert_eq!(blur_step(&p, step).v, blur_step_reference(&p, step).v, "blur {w}×{h} step {step}");
            }
            for (uw, uh) in [(w * 2, h * 2), (w * 2 - 1, h * 2 - 1), (w * 2, h * 2 - 1), (w.max(2) * 2 - 3, h * 2)] {
                let full = up(&p, uw, uh);
                assert_eq!(full.v, up_reference(&p, uw, uh).v, "up {w}×{h} → {uw}×{uh}");
                // The filter samples `up` one pixel at a time; every sample has the same bits.
                for y in 0..uh {
                    let taps = up_rows(&p, uh, y);
                    for x in 0..uw {
                        assert_eq!(up_at(&p, uw, &taps, x).to_bits(), full.v[y * uw + x].to_bits(), "up_at {w}×{h} → {uw}×{uh} at {x},{y}");
                    }
                }
            }
        }
    }

    /// The plain filter: every reference on its own, the remapping and the weight worked out for each pixel.
    fn run_reference(pass: &TonePass, u: &Plane) -> Vec<f32> {
        let (range_lo, range_hi) = range(u);
        let span = (range_hi - range_lo).max(1.0);
        let place = |t: f32| (t - range_lo) / span;
        let remap = |x: f32, g: f32| match pass.kind {
            ToneKind::Highlights => {
                let d = (x - g).max(0.0);
                x + knot(place(g), &pass.knots[0]) * pass.amount * (d - pass.sigma * (d / pass.sigma).tanh())
            }
            ToneKind::Shadows => {
                let below = ((g - x) / pass.sigma).clamp(0.0, 1.0);
                x + pass.amount * knot(place(x), &pass.knots[0]) * knot(place(g), &pass.knots[1]) * (below * below * (3.0 - 2.0 * below))
            }
        };
        let n = depth(u.w, u.h);
        let g = gaussian(Plane { w: u.w, h: u.h, v: u.v.clone() }, n);
        let hi = u.v.iter().copied().fold(f32::NEG_INFINITY, f32::max);
        let lo = quantile(&u.v, REF_LOW_QUANTILE);
        let refs = (((hi - lo) / REF_STEP).ceil() as usize + 1).clamp(2, MAX_REFS);
        let step = (hi - lo) / (refs - 1) as f32;
        let mut lap: Vec<Vec<f32>> = g[..n - 1].iter().map(|p| vec![0.0; p.v.len()]).collect();
        for r in (0..refs).map(|k| lo + step * k as f32) {
            let gr = gaussian(Plane { w: u.w, h: u.h, v: u.v.iter().map(|x| remap(*x, r)).collect() }, n);
            for (l, lap) in lap.iter_mut().enumerate() {
                let coarse = up(&gr[l + 1], g[l].w, g[l].h);
                for (i, o) in lap.iter_mut().enumerate() {
                    let wgt = (1.0 - (g[l].v[i].clamp(lo, hi) - r).abs() / step).max(0.0);
                    if wgt > 0.0 {
                        *o += wgt * (gr[l].v[i] - coarse.v[i]);
                    }
                }
            }
        }
        let mut o = Plane { w: g[n - 1].w, h: g[n - 1].h, v: g[n - 1].v.clone() };
        for (l, lap) in lap.iter().enumerate().rev() {
            o = up(&o, g[l].w, g[l].h);
            o.v.iter_mut().zip(lap).for_each(|(a, b)| *a += b);
        }
        let shift = quantile(&u.v, pass.keep) - quantile(&o.v, pass.keep);
        o.v.iter().map(|v| v + shift).collect()
    }

    #[test]
    fn the_fast_filter_matches_the_plain_one_exactly() {
        // Noise over 20 stops (the most references), then a smooth ramp with a hard edge.
        let ramp = Plane { w: 61, h: 47, v: (0..61 * 47).map(|i| (i % 61) as f32 * 0.09 - 9.0 + if i / 61 > 20 { 3.0 } else { 0.0 }).collect() };
        for u in [noise_plane(53, 38, 4), ramp] {
            for (shadows, highlights) in [(50.0, 0.0), (-70.0, 0.0), (0.0, 60.0), (0.0, -100.0)] {
                for pass in LocalTone::new(shadows, highlights).unwrap().passes {
                    let bits = |v: Vec<f32>| v.into_iter().map(f32::to_bits).collect::<Vec<_>>();
                    assert!(bits(pass.run(&u).v) == bits(run_reference(&pass, &u)), "shadows {shadows}, highlights {highlights}");
                }
            }
        }
    }

    #[test]
    fn one_value_remaps_as_the_whole_plane_does() {
        let u = noise_plane(53, 38, 7);
        let (lo, span) = (-16.0, 20.0);
        for pass in LocalTone::new(-70.0, 60.0).unwrap().passes {
            let lift = pass.lift(&u.v, lo, span);
            for g in [-12.0, -5.0, 1.5] {
                for (&x, all) in u.v.iter().zip(pass.remap_all(&u.v, &lift, g, lo, span)) {
                    assert_eq!(pass.remap(x, g, lo, span).to_bits(), all.to_bits(), "{:?}: {x} around {g}", pass.kind);
                }
            }
        }
    }

    #[test]
    fn quantile_is_the_sorted_element() {
        let p = noise_plane(301, 211, 9);
        let mut v = p.v.clone();
        // Ties and signed zeros, which `total_cmp` orders by their bits.
        v.extend([0.0, -0.0, 0.0, -0.0, 3.5, 3.5, f32::MIN_POSITIVE]);
        let mut sorted = v.clone();
        sorted.sort_by(f32::total_cmp);
        for q in [0.0, 0.001, 0.01, 0.25, 0.5, 0.99, 1.0] {
            let want = sorted[((sorted.len() - 1) as f32 * q).round() as usize];
            assert_eq!(quantile(&v, q).to_bits(), want.to_bits(), "q {q}");
        }
    }

    fn grey(w: usize, h: usize, f: impl Fn(usize, usize) -> f32) -> Vec<[f32; 4]> {
        (0..w * h).map(|i| f(i % w, i / w)).map(|v| [v, v, v, 1.0]).collect()
    }

    #[test]
    fn a_flat_image_is_unchanged() {
        let mut px = grey(64, 48, |_, _| 0.4);
        apply(&mut px, 64, 48, 100.0, -100.0, SRGB);
        assert!(px.iter().all(|q| (q[0] - 0.4).abs() < 1e-5));
    }

    #[test]
    fn shadows_raise_a_dark_area_without_a_halo() {
        // A 0.1 | 0.6 step (the dark half is the image's black point, which Photoshop barely
        // moves either): the bright half stays, and no halo forms on either side of the edge.
        let (w, h) = (256, 128);
        let mut px = grey(w, h, |x, _| if x < w / 2 { 0.1 } else { 0.6 });
        apply(&mut px, w, h, 100.0, 0.0, SRGB);
        let row = &px[64 * w..65 * w];
        assert!((row[w / 2 + 1][0] - 0.6).abs() < 0.002 && (row[w - 5][0] - 0.6).abs() < 0.002);
        let (far, near) = (row[10][0], row[w / 2 - 1][0]);
        assert!((far - 0.1).abs() < 0.004 && (far - near).abs() < 0.004, "{far} {near}");
    }

    #[test]
    fn grey_moves_as_in_photoshop() {
        // Mid-grey with 1 % black (0.015) and white (0.97) corners, Photoshop 25.4: Shadows +100
        // takes the grey from 127.5 to 165.3, Highlights −100 to 89.6 (of 255).
        let n = 256;
        let image = |c: f32| {
            grey(n, n, |x, y| {
                if x >= n - 26 && y >= n - 26 {
                    0.97
                } else if x >= n - 26 && y < 26 {
                    0.015
                } else {
                    c
                }
            })
        };
        for (s, hl, want) in [(100.0, 0.0, 165.3), (0.0, -100.0, 89.6)] {
            let mut px = image(0.5);
            apply(&mut px, n, n, s, hl, SRGB);
            let got = px[175 * n + 100][0] * 255.0;
            assert!((got - want).abs() < 5.0, "{s} {hl}: {got} vs {want}");
        }
    }

    #[test]
    fn highlights_lower_a_bright_area_and_keep_the_darkest() {
        let (w, h) = (192, 192);
        let mut px = grey(w, h, |x, y| if (64..128).contains(&x) && (64..128).contains(&y) { 0.8 } else { 0.2 });
        apply(&mut px, w, h, 0.0, -100.0, SRGB);
        assert!(px[96 * w + 96][0] < 0.75, "{}", px[96 * w + 96][0]);
        assert!((px[5 * w + 5][0] - 0.2).abs() < 0.01, "{}", px[5 * w + 5][0]);
    }

    #[test]
    fn smooth_gradients_stay_smooth() {
        // A soft ramp over eight stops, as in an out-of-focus background. Coefficients interpolated
        // between references too far apart drew contour lines across such ramps (Shadows +100 on
        // a D4 raw): the output must rise steadily, without ripples.
        let (w, h) = (640, 48);
        let mut px = grey(w, h, |x, _| crate::camera_raw::util::linear_to_srgb((x as f32 / (w - 1) as f32 * 8.0 - 9.0).exp2()));
        for (s, hl) in [(100.0, 0.0), (0.0, -100.0), (-100.0, 100.0)] {
            let mut p = px.clone();
            apply(&mut p, w, h, s, hl, SRGB);
            let row: Vec<f32> = (0..w).map(|x| crate::camera_raw::util::srgb_to_linear(p[24 * w + x][0]).max(1e-6).log2()).collect();
            let steps: Vec<f32> = row.windows(2).map(|d| d[1] - d[0]).collect();
            assert!(steps.iter().all(|d| *d > 0.0), "{s} {hl}: the ramp reverses");
            let jumps: Vec<f32> = steps.windows(2).map(|d| (d[1] - d[0]).abs()).collect();
            let ripple = jumps[16..jumps.len() - 16].iter().fold(0.0f32, |a, b| a.max(*b));
            // The ramp rises 0.0125 stops per pixel; its slope may change by a third at most.
            assert!(ripple < 0.004, "{s} {hl}: slope jumps by {ripple} stops per pixel");
        }
        px.clear();
    }

    #[test]
    fn the_result_does_not_depend_on_the_image_size() {
        let at = |n: usize| {
            let mut px = grey(n, n, |x, y| if x < n / 3 || y < n / 4 { 0.08 } else { 0.7 });
            apply(&mut px, n, n, 70.0, -60.0, SRGB);
            [px[(n / 8) * n + n / 8][0], px[(3 * n / 4) * n + 3 * n / 4][0]]
        };
        let (a, b) = (at(64), at(256));
        assert!((a[0] - b[0]).abs() < 0.02 && (a[1] - b[1]).abs() < 0.02, "{a:?} {b:?}");
    }
}
