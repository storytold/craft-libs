//! Reconstruction: inverse DCT, upsampling and colour conversion to pixels.

use super::alloc::zeroed;
use super::bands::convert_row;
use super::parse::{Component, Frame, Tables};
use super::{Error, Samples, ZIGZAG, err};

/// One dimension of the inverse DCT (A.3.3): `t[x][u] = C(u)/2 · cos((2x+1)uπ/16)`, and its
/// transpose.
pub(super) struct Idct {
    t: [[f32; 8]; 8],
    tt: [[f32; 8]; 8],
}

pub(super) fn idct_basis() -> Idct {
    let mut t = [[0f32; 8]; 8];
    for (x, row) in t.iter_mut().enumerate() {
        for (u, v) in row.iter_mut().enumerate() {
            let c = if u == 0 { std::f32::consts::FRAC_1_SQRT_2 } else { 1.0 };
            *v = c / 2.0 * (((2 * x + 1) * u) as f32 * std::f32::consts::PI / 16.0).cos();
        }
    }
    let mut tt = [[0f32; 8]; 8];
    for (x, row) in t.iter().enumerate() {
        for (u, &v) in row.iter().enumerate() {
            tt[u][x] = v;
        }
    }
    Idct { t, tt }
}

/// One block's samples (A.3.3): `blk` (zigzag order) dequantized with `q`, inverse transformed,
/// level-shifted and clamped to `0..=max`, written to the 8 rows of 8 at the start of `out`
/// that are `stride` apart. Rows that `out` doesn't reach are left out. The coefficients past
/// zigzag index `last` are zero (63 when that is not known).
pub(super) fn idct_block(blk: &[i32; 64], last: usize, q: &[u16; 64], idct: &Idct, max: f32, out: &mut [f32], stride: usize) {
    let (basis, tt) = (&idct.t, &idct.tt);
    let shift = (max + 1.0) / 2.0;
    let coded = blk.get(..=last).unwrap_or(blk);
    if coded.get(1..).unwrap_or_default().iter().all(|&c| c == 0) {
        // Only DC: every sample is T[y][0] · T[x][0] · F[0][0], the same products the full
        // transform below sums (its other terms are zero), so the result is identical.
        let t = basis[0][0];
        let v = (t * (t * (blk[0] as f32 * f32::from(q[0]))) + shift).clamp(0.0, max);
        for y in 0..8 {
            if let Some(row) = out.get_mut(y * stride..y * stride + 8) {
                row.fill(v);
            }
        }
        return;
    }
    // F[v][u], dequantized, and which rows v hold a coefficient.
    let mut f = [[0f32; 8]; 8];
    let mut rows = 0u8;
    for ((&c, &z), &qk) in coded.iter().zip(&ZIGZAG).zip(q) {
        f[z / 8][z % 8] = c as f32 * f32::from(qk);
        rows |= u8::from(c != 0) << (z / 8);
    }
    // Rows: r[v][x] = Σu T[x][u] F[v][u]; then columns: s[y][x] = Σv T[y][v] r[v][x]. Each sum is
    // taken in order of u (of v), eight values of x at a time; a zero term changes no sum but the
    // sign of a zero, which the level shift then removes, so the rows add every term without
    // a branch, and only rows without a coefficient are left out.
    let mut r = [[0f32; 8]; 8];
    for (v, (fv, rv)) in f.iter().zip(r.iter_mut()).enumerate() {
        if rows & (1 << v) == 0 {
            continue;
        }
        let mut acc = [-0.0f32; 8];
        for (&fu, tu) in fv.iter().zip(tt) {
            for (a, &t) in acc.iter_mut().zip(tu) {
                *a += t * fu;
            }
        }
        *rv = acc;
    }
    for (y, ty) in basis.iter().enumerate() {
        let mut acc = [-0.0f32; 8];
        for (v, (&t, rv)) in ty.iter().zip(&r).enumerate() {
            if rows & (1 << v) != 0 {
                for (a, &rx) in acc.iter_mut().zip(rv) {
                    *a += t * rx;
                }
            }
        }
        if let Some(row) = out.get_mut(y * stride..y * stride + 8) {
            for (o, a) in row.iter_mut().zip(acc) {
                *o = (a + shift).clamp(0.0, max);
            }
        }
    }
}

/// The component's samples (padded to whole blocks, row stride `bw * 8`), level-shifted and
/// clamped to `0..=max`.
pub(super) fn reconstruct(comp: &Component, q: &[u16; 64], idct: &Idct, max: f32) -> Result<Vec<f32>, Error> {
    let stride = comp.bw * 8;
    let mut plane = zeroed(stride * comp.bh * 8)?;
    for (n, blk) in comp.coefs.iter().enumerate() {
        let (bx, by) = (n % comp.bw, n / comp.bw);
        if let Some(out) = plane.get_mut(by * 8 * stride + bx * 8..) {
            idct_block(blk, 63, q, idct, max, out, stride);
        }
    }
    Ok(plane)
}

pub(super) fn idct_basis_n(n: usize) -> Vec<Vec<f32>> {
    let mut t = vec![vec![0f32; n]; n];
    for (x, row) in t.iter_mut().enumerate() {
        for (u, v) in row.iter_mut().enumerate() {
            let c = if u == 0 { std::f32::consts::FRAC_1_SQRT_2 } else { 1.0 };
            *v = c / 2.0 * (((2 * x + 1) * u) as f32 * std::f32::consts::PI / (2 * n) as f32).cos();
        }
    }
    t
}

/// One block's reduced `n × n` samples (`n` is 4, 2 or 1), dequantized with `q`, inverse
/// transformed, level-shifted and clamped to `0..=max`, written to `n` rows of `n` at `out`
/// that are `stride` apart.
pub(super) fn idct_block_scaled(blk: &[i32; 64], q: &[u16; 64], basis: &[Vec<f32>], max: f32, out: &mut [f32], stride: usize, n: usize) {
    let shift = (max + 1.0) / 2.0;
    if n == 1 || blk[1..].iter().all(|&c| c == 0) {
        let t = basis[0][0];
        let v = (t * (t * (blk[0] as f32 * f32::from(q[0]))) + shift).clamp(0.0, max);
        for y in 0..n {
            if let Some(row) = out.get_mut(y * stride..y * stride + n) {
                row.fill(v);
            }
        }
        return;
    }
    let mut f = [[0f32; 8]; 8];
    for (k, (&c, &z)) in blk.iter().zip(&ZIGZAG).enumerate() {
        if c != 0 {
            let (v, u) = (z / 8, z % 8);
            if v < n && u < n {
                f[v][u] = c as f32 * f32::from(q[k]);
            }
        }
    }
    let mut r = vec![vec![0f32; n]; n];
    for v in 0..n {
        for x in 0..n {
            let mut acc = 0.0f32;
            for u in 0..n {
                acc += basis[x][u] * f[v][u];
            }
            r[v][x] = acc;
        }
    }
    for (y, basis_row) in basis.iter().enumerate().take(n) {
        if let Some(row) = out.get_mut(y * stride..y * stride + n) {
            for (x, o) in row.iter_mut().enumerate() {
                let mut acc = 0.0f32;
                for v in 0..n {
                    acc += basis_row[v] * r[v][x];
                }
                *o = (acc + shift).clamp(0.0, max);
            }
        }
    }
}

pub(super) fn reconstruct_scaled(comp: &Component, q: &[u16; 64], basis: &[Vec<f32>], max: f32, n: usize) -> Result<Vec<f32>, Error> {
    let stride = comp.bw * n;
    let mut plane = zeroed(stride * comp.bh * n)?;
    for (idx, blk) in comp.coefs.iter().enumerate() {
        let (bx, by) = (idx % comp.bw, idx / comp.bw);
        if let Some(out) = plane.get_mut(by * n * stride + bx * n..) {
            idct_block_scaled(blk, q, basis, max, out, stride, n);
        }
    }
    Ok(plane)
}

/// An output coordinate's two neighboring component samples and the weight of the second.
pub(super) type UpsampleStep = (usize, usize, f32);

/// For each output coordinate: the two neighboring component samples and the weight of the
/// second (centered linear interpolation of a subsampled component).
pub(super) fn upsample_map(out: usize, samples: usize, factor: usize, fmax: usize) -> Result<Vec<UpsampleStep>, Error> {
    let last = samples.saturating_sub(1);
    let mut map = zeroed(out)?;
    for (x, step) in map.iter_mut().enumerate() {
        let s = ((x as f32 + 0.5) * factor as f32 / fmax as f32 - 0.5).max(0.0);
        let x0 = (s.floor() as usize).min(last);
        *step = (x0, (x0 + 1).min(last), (s - x0 as f32).clamp(0.0, 1.0));
    }
    Ok(map)
}

/// Whether a frame's components, with identifiers `ids`, hold YCbCr (or YCCK) to convert, as
/// [`Decoded::components`] describes: three components unless the Adobe transform is 0 or the
/// identifiers are `R`, `G`, `B`; four only with Adobe transform 2.
pub(super) fn is_ycc(ids: impl Iterator<Item = u8>, adobe_transform: Option<u8>) -> bool {
    let ids: Vec<u8> = ids.collect();
    match ids.len() {
        3 => adobe_transform != Some(0) && ids != *b"RGB",
        4 => adobe_transform == Some(2),
        _ => false,
    }
}

/// YCbCr → RGB (JFIF / T.871) of samples centred on `center`; for YCCK the result is the
/// inverted CMY of Adobe's convention, i.e. the ink amounts.
#[inline]
pub(super) fn ycc_to_rgb(yy: f32, cb: f32, cr: f32, center: f32) -> [f32; 3] {
    let (cb, cr) = (cb - center, cr - center);
    [yy + 1.402 * cr, yy - 0.344_136 * cb - 0.714_136 * cr, yy + 1.772 * cb]
}

/// The output colour of one pixel's `nc` reconstructed samples (`0..=max`), in place.
pub(super) fn to_color(px: &mut [f32; 4], nc: usize, ycc: bool, max: f32) {
    if ycc {
        let [r, g, b] = ycc_to_rgb(px[0], px[1], px[2], (max + 1.0) / 2.0);
        (px[0], px[1], px[2]) = (r, g, b);
        if nc == 4 {
            px[3] = max - px[3];
        }
    } else if nc == 4 {
        // Adobe-style CMYK is stored inverted (max = no ink).
        for p in px {
            *p = max - *p;
        }
    }
}

/// An 8-bit output sample: `p` clamped to `0..=255` and rounded half away from zero (a NaN gives
/// 0).
///
/// Written so that it vectorizes, without a float-to-integer conversion (which saturates, and
/// SSE2 does that one lane at a time): on `0..=255`, adding 2²³ rounds `p` to the nearest integer,
/// ties to even, which is then in the low bits; a tie that went down (`p − r = ½`) goes up. Equal to
/// `p.clamp(0.0, 255.0).round() as u8` for every `f32`, NaN included (checked over all 2³² inputs).
/// This takes `f32` sums rounded to single precision, as on every target with SSE2 or wasm; on
/// x87 (i586), which may keep `p + 2²³` at a wider precision, a tie could round down.
#[inline]
pub(super) fn to_u8(p: f32) -> u8 {
    const MAGIC: f32 = 8_388_608.0;
    #[expect(clippy::manual_clamp, reason = "clamp keeps a NaN, which must give 0")]
    let p = p.max(0.0).min(255.0);
    let x = p + MAGIC;
    let r = x - MAGIC;
    let n = x.to_bits().wrapping_sub(MAGIC.to_bits()) as i32;
    (n + i32::from(p - r == 0.5)) as u8
}

/// `top = a + (b − a)·fx` of every output column of a source row (`a`, `b` at the columns `xs`
/// names; a column past the row reads as 0): the horizontal half of the interpolation.
pub(super) fn across(xs: &[UpsampleStep], row: &[f32], line: &mut [f32]) {
    let at = |x: usize| row.get(x).copied().unwrap_or(0.0);
    for (o, &(x0, x1, fx)) in line.iter_mut().zip(xs) {
        *o = at(x0) + (at(x1) - at(x0)) * fx;
    }
}

/// `top + (bottom − top)·fy` of each column: the vertical half of the interpolation (a column
/// past `top` or `bottom` reads as 0).
pub(super) fn blend(line: &mut [f32], top: &[f32], bottom: &[f32], fy: f32) {
    if top.len() >= line.len() && bottom.len() >= line.len() {
        for ((o, &t), &b) in line.iter_mut().zip(top).zip(bottom) {
            *o = t + (b - t) * fy;
        }
    } else {
        for (x, o) in line.iter_mut().enumerate() {
            let (t, b) = (top.get(x).copied().unwrap_or(0.0), bottom.get(x).copied().unwrap_or(0.0));
            *o = t + (b - t) * fy;
        }
    }
}

/// The last sample a map `xs` of [`upsample_map`] reads, if it is the map of a component with
/// half the output's columns: output column 0 at sample 0, and columns 2k + 1 and 2k + 2 a
/// quarter and three quarters of the way from sample k to the next (to sample k itself at the
/// end).
pub(super) fn half_map(xs: &[UpsampleStep]) -> Option<usize> {
    let last = xs.iter().map(|s| s.1).max()?;
    let expected = |x: usize| match x {
        0 => (0, last.min(1), 0.0),
        _ => {
            let k = (x - 1) / 2;
            (k, last.min(k + 1), if x % 2 == 1 { 0.25 } else { 0.75 })
        }
    };
    xs.iter().enumerate().all(|(x, &s)| s == expected(x)).then_some(last)
}

/// [`across`] for a map that [`half_map`] recognised, whose last sample is `last`: the same
/// operations on the same samples, two output columns per sample pair.
fn across_half(last: usize, row: &[f32], line: &mut [f32]) {
    let Some(a) = row.get(..=last) else { return };
    let Some((first, rest)) = line.split_first_mut() else { return };
    let (a0, a1) = (a[0], a[last.min(1)]);
    *first = a0 + (a1 - a0) * 0.0;
    let (pairs, tail) = rest.as_chunks_mut::<2>();
    // Pairs k < last lie between samples k and k + 1; a pair k ≥ last between sample `last` and
    // itself.
    let (body, end) = pairs.split_at_mut(pairs.len().min(last));
    for ((o, &s0), &s1) in body.iter_mut().zip(a).zip(&a[1..]) {
        let d = s1 - s0;
        *o = [s0 + d * 0.25, s0 + d * 0.75];
    }
    // `s − s` is +0 for a finite sample.
    let (s, d) = (a[last], 0.0);
    end.fill([s + d * 0.25, s + d * 0.75]);
    if let Some(o) = tail.first_mut() {
        let k = pairs.len();
        let (s0, s1) = (a[k.min(last)], a[(k + 1).min(last)]);
        *o = s0 + (s1 - s0) * 0.25;
    }
}

/// The horizontal halves of the last two source rows of a component subsampled across, source
/// row `r` in slot `r % 2`: an output row interpolates between consecutive source rows, and each
/// source row serves several output rows.
pub(super) struct Across {
    slots: [(usize, Vec<f32>); 2],
    /// [`half_map`] of the component's map.
    half: Option<usize>,
}

impl Across {
    /// For a component with the map `xs` (none when it is not subsampled across) and an output
    /// `w` columns wide. `zeros` makes its two rows, of the length it is given.
    pub(super) fn new<E>(xs: Option<&[UpsampleStep]>, w: usize, zeros: impl Fn(usize) -> Result<Vec<f32>, E>) -> Result<Self, E> {
        let w = if xs.is_some() { w } else { 0 };
        let half = xs.and_then(half_map);
        Ok(Across { slots: [(usize::MAX, zeros(w)?), (usize::MAX, zeros(w)?)], half })
    }

    /// Forget the rows held (their source rows are decoded again).
    pub(super) fn clear(&mut self) {
        for s in &mut self.slots {
            s.0 = usize::MAX;
        }
    }

    /// Make slot `r % 2` hold source row `r`, which `row` gives.
    pub(super) fn load<'r>(&mut self, xs: &[UpsampleStep], r: usize, row: impl FnOnce() -> &'r [f32]) {
        if let Some((at, line)) = self.slots.get_mut(r % 2)
            && *at != r
        {
            let row = row();
            match self.half {
                Some(last) if row.len() > last => across_half(last, row, line),
                _ => across(xs, row, line),
            }
            *at = r;
        }
    }

    /// Source row `r`, interpolated across (after [`Across::load`]).
    pub(super) fn get(&self, r: usize) -> &[f32] {
        self.slots.get(r % 2).map(|(_, l)| l.as_slice()).unwrap_or_default()
    }
}

/// A component's reconstructed samples and how they map onto the output grid.
struct Plane {
    data: Vec<f32>,
    stride: usize,
    /// The interpolation of a component subsampled across (down), as [`upsample_map`] makes it;
    /// `None` when the component has a sample for every output column (row). That map would be
    /// the identity with weights of zero, which leaves every (finite, non-negative) sample as it
    /// is, so the rows are read straight from the plane.
    xs: Option<Vec<UpsampleStep>>,
    ys: Option<Vec<UpsampleStep>>,
}

impl Plane {
    /// `data` of a component with `cw` × `ch` samples at sampling factors `h` × `v`, for an
    /// output of `w` × `ht` pixels; `(hmax, vmax)` are the frame's largest factors.
    fn new(
        data: Vec<f32>,
        stride: usize,
        (w, ht): (usize, usize),
        (cw, ch): (usize, usize),
        (h, v): (usize, usize),
        (hmax, vmax): (usize, usize),
    ) -> Result<Self, Error> {
        let xs = (h != hmax).then(|| upsample_map(w, cw, h, hmax)).transpose()?;
        let ys = (v != vmax).then(|| upsample_map(ht, ch, v, vmax)).transpose()?;
        Ok(Plane { data, stride, xs, ys })
    }

    fn row(&self, r: usize) -> &[f32] {
        self.data.get(r * self.stride..(r + 1) * self.stride).unwrap_or_default()
    }
}

/// One component's output rows, interpolated as the per-pixel form `top + (bottom − top)·fy`
/// with `top = a + (b − a)·fx` (and the same for `bottom`) gives them, operation for operation.
struct RowSource<'a> {
    plane: &'a Plane,
    line: Vec<f32>,
    across: Across,
}

impl<'a> RowSource<'a> {
    fn new(plane: &'a Plane, w: usize) -> Result<Self, Error> {
        let line = if plane.ys.is_some() { w } else { 0 };
        Ok(RowSource { plane, line: zeroed(line)?, across: Across::new(plane.xs.as_deref(), w, zeroed)? })
    }

    /// Output row `y`, `w` samples.
    fn output_row(&mut self, y: usize, w: usize) -> &[f32] {
        let p = self.plane;
        let (y0, y1, fy) = p.ys.as_ref().and_then(|m| m.get(y).copied()).unwrap_or((y, y, 0.0));
        if let Some(xs) = &p.xs {
            self.across.load(xs, y0, || p.row(y0));
            self.across.load(xs, y1, || p.row(y1));
            if p.ys.is_none() {
                // `top + (bottom − top)·0` with `bottom = top` is `top`.
                return self.across.get(y);
            }
            blend(&mut self.line, self.across.get(y0), self.across.get(y1), fy);
        } else if p.ys.is_some() {
            blend(&mut self.line, p.row(y0), p.row(y1), fy);
        } else {
            return p.row(y).get(..w).unwrap_or_default();
        }
        &self.line
    }
}

/// The planes' output row `y` (one row per plane).
fn output_rows<'a>(sources: &'a mut [RowSource<'_>], y: usize, w: usize) -> [&'a [f32]; 4] {
    let mut src: [&[f32]; 4] = [&[]; 4];
    for (rs, s) in sources.iter_mut().zip(src.iter_mut()) {
        *s = rs.output_row(y, w);
    }
    src
}

/// Interleaved output samples of `w` × `h` pixels from the component planes: upsampled, colour
/// converted ([`to_color`]) and rounded, a row at a time. 8-bit samples (`max` 255) go through
/// [`convert_row`], which gives the bytes of [`to_color`] and [`to_u8`].
fn emit(planes: &[Plane], (w, h): (usize, usize), ycc: bool, max: f32) -> Result<Samples, Error> {
    let nc = planes.len();
    let row_len = (w * nc).max(1);
    let mut sources = planes.iter().map(|p| RowSource::new(p, w)).collect::<Result<Vec<_>, Error>>()?;
    if max > 255.0 {
        let mut wide = zeroed(w * h * nc)?;
        let mut px = [0f32; 4];
        for (y, out) in wide.chunks_exact_mut(row_len).enumerate() {
            let src = output_rows(&mut sources, y, w);
            for (x, o) in out.chunks_exact_mut(nc.max(1)).enumerate() {
                for (p, row) in px.iter_mut().zip(&src) {
                    *p = row.get(x).copied().unwrap_or(0.0);
                }
                to_color(&mut px, nc, ycc, max);
                for (o, &p) in o.iter_mut().zip(&px) {
                    *o = (p.clamp(0.0, max) * 65535.0 / max).round() as u16;
                }
            }
        }
        Ok(Samples::U16(wide))
    } else {
        let mut narrow = zeroed(w * h * nc)?;
        for (y, out) in narrow.chunks_exact_mut(row_len).enumerate() {
            let src = output_rows(&mut sources, y, w);
            convert_row(&src, nc, ycc, out);
        }
        Ok(Samples::U8(narrow))
    }
}

/// Turn the coefficients into interleaved output samples.
pub(super) fn render(frame: Frame, tables: &Tables, adobe_transform: Option<u8>) -> Result<(u8, Samples), Error> {
    let max = if frame.precision > 8 { 4095.0 } else { 255.0 };
    let idct = idct_basis();
    let (w, h) = (frame.width, frame.height);
    let mut planes = Vec::with_capacity(frame.comps.len());
    for comp in &frame.comps {
        // A component no scan reached has only zero coefficients; any defined table will do.
        let q = comp.quant.or_else(|| tables.quant.get(comp.tq).copied().flatten());
        let q = q.ok_or_else(|| err("component uses an undefined quantization table"))?;
        let plane = reconstruct(comp, &q, &idct, max)?;
        planes.push(Plane::new(plane, comp.bw * 8, (w, h), (comp.cw, comp.ch), (comp.h, comp.v), (frame.hmax, frame.vmax))?);
    }
    let ycc = is_ycc(frame.comps.iter().map(|c| c.id), adobe_transform);
    Ok((planes.len() as u8, emit(&planes, (w, h), ycc, max)?))
}

pub(super) fn render_scaled(frame: Frame, tables: &Tables, adobe_transform: Option<u8>, shrink: u8) -> Result<(u32, u32, u8, Samples), Error> {
    let n = 8usize >> shrink;
    let max = if frame.precision > 8 { 4095.0 } else { 255.0 };
    let basis = idct_basis_n(n);
    let w = frame.width.div_ceil(1 << shrink);
    let h = frame.height.div_ceil(1 << shrink);
    let mut planes = Vec::with_capacity(frame.comps.len());
    for comp in &frame.comps {
        let q = comp.quant.or_else(|| tables.quant.get(comp.tq).copied().flatten());
        let q = q.ok_or_else(|| err("component uses an undefined quantization table"))?;
        let plane = reconstruct_scaled(comp, &q, &basis, max, n)?;
        let (cw, ch) = (comp.cw.div_ceil(1 << shrink), comp.ch.div_ceil(1 << shrink));
        planes.push(Plane::new(plane, comp.bw * n, (w, h), (cw, ch), (comp.h, comp.v), (frame.hmax, frame.vmax))?);
    }
    let ycc = is_ycc(frame.comps.iter().map(|c| c.id), adobe_transform);
    let samples = emit(&planes, (w, h), ycc, max)?;
    Ok((w as u32, h as u32, planes.len() as u8, samples))
}
