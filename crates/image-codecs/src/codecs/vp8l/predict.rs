//! The subtract-green and predictor transforms (RFC 9649 §4.1, §4.3): pixels become ARGB with
//! green subtracted from red and blue, then each one becomes its difference from a prediction
//! made from already-decoded neighbours. The predictor is chosen per tile of
//! 2^[`TILE_BITS`] × 2^[`TILE_BITS`] pixels as the one of [`CANDIDATES`] (6 of the 14) with the
//! smallest sum of absolute differences over [`CHOOSE_ROWS`] of the tile.
//!
//! Rows are handled as bytes in memory order (blue, green, red, alpha: a little-endian ARGB
//! `u32`), so the per-channel arithmetic runs over plain byte slices. Bands of tile rows are
//! independent and run in parallel; each converts its rows (and the one above) from the source
//! itself, so no full-frame ARGB copy exists besides the residuals.

use super::{Pixels, par_chunks_map};
use crate::error::CodecError;
use crate::options::alloc_zeroed;

/// Predictor tiles are 32 × 32 pixels.
pub(super) const TILE_BITS: u32 = 5;
const TILE: usize = 1 << TILE_BITS;
/// The predictors a tile chooses from, the first on a tie: left, top, their mean, select, and
/// the full and half gradients. The other eight (the decoder knows all 14) rarely win and would
/// more than double the cost of choosing.
const CANDIDATES: [u8; 6] = [1, 2, 7, 11, 12, 13];
/// The rows of a tile (counted from its top) the choice looks at.
const CHOOSE_ROWS: [usize; 4] = [0, 8, 16, 24];
/// What the decoder predicts for the top-left pixel (and mode 0): opaque black.
const BLACK: [u8; 4] = [0, 0, 0, 255];

/// The residual image and the predictor chosen per tile (the green channel of the sub-image).
pub(super) struct Residuals {
    pub px: Vec<u32>,
    pub modes: Vec<u32>,
    pub tiles_x: usize,
}

/// Residuals for `src`; `forced` uses one predictor for every tile instead of choosing.
pub(super) fn residuals(src: Pixels<'_>, w: usize, h: usize, forced: Option<u8>) -> Result<Residuals, CodecError> {
    let mut px = alloc_zeroed::<u32>(w * h)?;
    let tiles_x = w.div_ceil(TILE);
    let bands = par_chunks_map(&mut px, w * TILE, |i, out| band(src, w, i * TILE, out, forced));
    let mut modes = alloc_zeroed(h.div_ceil(TILE) * tiles_x)?;
    for (out, band) in modes.chunks_exact_mut(tiles_x).zip(bands) {
        for (out, mode) in out.iter_mut().zip(band?) {
            *out = u32::from(mode) << 8;
        }
    }
    Ok(Residuals { px, modes, tiles_x })
}

/// One band of tile rows starting at row `y0`, written to `out`; returns the band's modes.
fn band(src: Pixels<'_>, w: usize, y0: usize, out: &mut [u32], forced: Option<u8>) -> Result<Vec<u8>, CodecError> {
    let y1 = y0 + out.len() / w;
    let first = y0.saturating_sub(1);
    let mut rows = alloc_zeroed((y1 - first) * w * 4)?;
    for (y, row) in (first..y1).zip(rows.chunks_exact_mut(w * 4)) {
        src.argb_row(y, w, row);
    }
    let band = Band { rows: &rows, w, first };
    let mut modes = alloc_zeroed(w.div_ceil(TILE))?;
    let mut pred = alloc_zeroed(w * 4)?;
    match forced {
        Some(mode) => modes.fill(mode),
        None => band.choose(y0, y1, &mut pred, &mut modes)?,
    }
    for (y, out_row) in (y0..y1).zip(out.chunks_exact_mut(w)) {
        band.predict_row(y, &modes, &mut pred);
        // The residuals as one byte loop over the row (in place of the prediction), then stored
        // as pixels.
        for (p, &c) in pred.iter_mut().zip(band.cur(y)) {
            *p = c.wrapping_sub(*p);
        }
        for (o, &r) in out_row.iter_mut().zip(pred.as_chunks::<4>().0) {
            *o = u32::from_le_bytes(r);
        }
    }
    Ok(modes)
}

/// The converted rows `first..` of a band.
struct Band<'a> {
    rows: &'a [u8],
    w: usize,
    first: usize,
}

impl Band<'_> {
    fn cur(&self, y: usize) -> &[u8] {
        let r = y - self.first;
        &self.rows[r * self.w * 4..(r + 1) * self.w * 4]
    }

    /// The row above `y` and one more pixel: the first of row `y`, which the decoder reads as
    /// the top-right neighbour of the row's last pixel.
    fn up(&self, y: usize) -> &[u8] {
        let r = y - self.first;
        &self.rows[(r - 1) * self.w * 4..r * self.w * 4 + 4]
    }

    /// The x range of tile `tx` the tile's predictor applies to (column 0 always uses T).
    fn span(&self, tx: usize) -> (usize, usize) {
        ((tx * TILE).max(1), ((tx + 1) * TILE).min(self.w))
    }

    /// The predictor per tile with the smallest sum of absolute residuals over sampled rows of
    /// the band.
    fn choose(&self, y0: usize, y1: usize, pred: &mut [u8], modes: &mut [u8]) -> Result<(), CodecError> {
        const N: usize = CANDIDATES.len();
        let mut cost = alloc_zeroed::<u64>(modes.len() * N)?;
        for y in CHOOSE_ROWS.iter().map(|&r| y0 + r).filter(|&y| y >= 1 && y < y1) {
            let (cur, up) = (self.cur(y), self.up(y));
            for (j, &mode) in CANDIDATES.iter().enumerate() {
                predict(mode, cur, up, 1, self.w, &mut pred[4..]);
                for tx in 0..modes.len() {
                    let (x0, x1) = self.span(tx);
                    cost[tx * N + j] += sad(&cur[x0 * 4..x1 * 4], &pred[x0 * 4..x1 * 4]);
                }
            }
        }
        for (mode, c) in modes.iter_mut().zip(cost.as_chunks::<N>().0) {
            *mode = (0..N).min_by_key(|&j| c[j]).map_or(CANDIDATES[0], |j| CANDIDATES[j]);
        }
        Ok(())
    }

    /// The decoder's prediction for every pixel of row `y`.
    fn predict_row(&self, y: usize, modes: &[u8], pred: &mut [u8]) {
        let cur = self.cur(y);
        if y == 0 {
            // The top row: black for the first pixel, then the left neighbour.
            pred[..4].copy_from_slice(&BLACK);
            pred[4..].copy_from_slice(&cur[..cur.len() - 4]);
            return;
        }
        let up = self.up(y);
        pred[..4].copy_from_slice(&up[..4]);
        for (tx, &mode) in modes.iter().enumerate() {
            let (x0, x1) = self.span(tx);
            if x0 < x1 {
                predict(mode, cur, up, x0, x1, &mut pred[x0 * 4..x1 * 4]);
            }
        }
    }
}

/// Sum of the residuals' magnitudes, each byte read as a signed difference.
fn sad(cur: &[u8], pred: &[u8]) -> u64 {
    // At most one tile row (128 bytes) of magnitudes up to 128 each: a u16 sum cannot overflow
    // and keeps the loop in narrow vector lanes.
    debug_assert!(cur.len() <= TILE * 4);
    let s: u16 = cur.iter().zip(pred).map(|(&c, &p)| u16::from((c.wrapping_sub(p) as i8).unsigned_abs())).sum();
    u64::from(s)
}

/// Predictions of `mode` for pixels `x0..x1` (`x0` ≥ 1) of a row below the first, as the decoder
/// makes them: L, T, TL and TR are the left, top, top-left and top-right neighbours.
pub(super) fn predict(mode: u8, cur: &[u8], up: &[u8], x0: usize, x1: usize, out: &mut [u8]) {
    let (a, b) = (x0 * 4, x1 * 4);
    let l = &cur[a - 4..b - 4];
    let t = &up[a..b];
    let tl = &up[a - 4..b - 4];
    let tr = &up[a + 4..b + 4];
    match mode {
        0 => out.as_chunks_mut::<4>().0.fill(BLACK),
        1 => out.copy_from_slice(l),
        2 => out.copy_from_slice(t),
        3 => out.copy_from_slice(tr),
        4 => out.copy_from_slice(tl),
        5 => map3(out, l, tr, t, |l, tr, t| avg(avg(l, tr), t)),
        6 => map2(out, l, tl, avg),
        7 => map2(out, l, t, avg),
        8 => map2(out, tl, t, avg),
        9 => map2(out, t, tr, avg),
        10 => map4(out, [l, tl, t, tr], |[l, tl, t, tr]| avg(avg(l, tl), avg(t, tr))),
        11 => select(out, l, t, tl),
        12 => map3(out, l, t, tl, |l, t, tl| (i16::from(l) + i16::from(t) - i16::from(tl)).clamp(0, 255) as u8),
        _ => map3(out, l, t, tl, |l, t, tl| {
            let a = i16::from(avg(l, t));
            (a + (a - i16::from(tl)) / 2).clamp(0, 255) as u8
        }),
    }
}

/// The rounded-down mean, in u8 lanes (the same value as `(a + b) / 2` in a wider type).
fn avg(a: u8, b: u8) -> u8 {
    (a & b) + ((a ^ b) >> 1)
}

fn map2(out: &mut [u8], a: &[u8], b: &[u8], f: impl Fn(u8, u8) -> u8) {
    for ((o, &a), &b) in out.iter_mut().zip(a).zip(b) {
        *o = f(a, b);
    }
}

fn map3(out: &mut [u8], a: &[u8], b: &[u8], c: &[u8], f: impl Fn(u8, u8, u8) -> u8) {
    for (((o, &a), &b), &c) in out.iter_mut().zip(a).zip(b).zip(c) {
        *o = f(a, b, c);
    }
}

fn map4(out: &mut [u8], [a, b, c, d]: [&[u8]; 4], f: impl Fn([u8; 4]) -> u8) {
    for ((((o, &a), &b), &c), &d) in out.iter_mut().zip(a).zip(b).zip(c).zip(d) {
        *o = f([a, b, c, d]);
    }
}

/// Mode 11: L or T, whichever the gradient estimate L + T - TL is closer to (summed over the
/// four channels); T on a tie. Branch-free per pixel, so the loop can run in vector lanes.
fn select(out: &mut [u8], l: &[u8], t: &[u8], tl: &[u8]) {
    let dist = |a: [u8; 4], b: [u8; 4]| -> u32 { (0..4).map(|i| u32::from(a[i].abs_diff(b[i]))).sum() };
    for (((o, &l), &t), &tl) in out.as_chunks_mut::<4>().0.iter_mut().zip(l.as_chunks::<4>().0).zip(t.as_chunks::<4>().0).zip(tl.as_chunks::<4>().0) {
        // |estimate - L| = |T - TL| and |estimate - T| = |L - TL|.
        let take_l = 0u32.wrapping_sub(u32::from(dist(t, tl) < dist(l, tl)));
        let (l, t) = (u32::from_le_bytes(l), u32::from_le_bytes(t));
        *o = ((l & take_l) | (t & !take_l)).to_le_bytes();
    }
}
