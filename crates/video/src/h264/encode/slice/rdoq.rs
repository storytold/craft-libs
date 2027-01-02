//! Rate-distortion optimised quantisation of one residual block.
//!
//! A coefficient `c` quantises to the level `y = |c| · MF / 2^qbits` before rounding, in units of the quantiser step:
//! with the H.264 transforms (orthogonal up to the per-position scaling that `MF` undoes), coding the level `l` instead
//! costs `Qstep² · (y − l)²` of squared error in the picture. With the mode-decision lambda `0.85 · 2^((QP − 12) / 3)`
//! and `Qstep = 0.625 · 2^(QP / 6)` the trade-off per bit, `lambda / Qstep²`, is the same at every QP. Each level is
//! chosen between rounding to nearest, one less and zero by squared error plus that trade-off times its CABAC cost
//! (significance, last and level bins at the slice's current context states, the sign as a bypass bit), visiting the
//! coefficients from the last one back as the level contexts do; then the last coefficient kept is chosen the same
//! way, down to dropping the whole block.

use crate::h264::encode::cabac::{Contexts, CostTable};
use crate::h264::encode::tables::{LAST8X8, SIG8X8_FRAME};

/// `lambda / Qstep²` per bit (see the module documentation).
const LAMBDA_PER_BIT: f64 = 0.85 / (16.0 * 0.390_625);

/// The share of the mode-decision lambda the levels are chosen with. On five natural 1080p clips at 8 Mbit/s, one pass,
/// 0.7 measured 0.02 dB more luma PSNR than the full lambda, and 0.3 points more VMAF.
const RDOQ_LAMBDA: f64 = 0.7;

/// The kinds of blocks the quantiser codes (their CABAC context sets, 9.3.3.1.3).
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Kind {
    /// A 4x4 luma block of 16 coefficients.
    Luma4x4,
    /// The 15 AC coefficients of an Intra 16x16 luma 4x4 block.
    LumaAc,
    /// An 8x8 luma block.
    Luma8x8,
}

/// The context offsets of a block kind: coded_block_flag, significance, last and level contexts, the cap on the
/// level context's count of levels above one, and how many coefficients the block codes.
struct Sets {
    cbf: Option<usize>,
    sig: usize,
    last: usize,
    abs: usize,
    max_gt1: usize,
}

fn sets(kind: Kind) -> Sets {
    // ctxBlockCat offsets (Table 9-40) for categories 1 and 2; the 8x8 contexts are separate.
    let (cat_sig, cat_abs, cat_cbf) = match kind {
        Kind::LumaAc => (15, 10, 4),
        Kind::Luma4x4 => (29, 20, 8),
        Kind::Luma8x8 => return Sets { cbf: None, sig: 402, last: 417, abs: 426, max_gt1: 4 },
    };
    Sets { cbf: Some(85 + cat_cbf + 1), sig: 105 + cat_sig, last: 166 + cat_sig, abs: 227 + cat_abs, max_gt1: 4 }
}

/// Cost (1/256 bit) of coding `bin` with context `ctx` in state `states`.
#[inline]
fn bin(states: &Contexts, cost: &CostTable, ctx: usize, bin: bool) -> u32 {
    let s = states.0.get(ctx).copied().unwrap_or(0);
    let mps = s & 1 == 1;
    cost.cost[(s >> 1) as usize & 63][usize::from(bin == mps)]
}

/// Bypass bits of the Exp-Golomb (k = 0) suffix for `v`.
fn eg0_bits(v: u32) -> u32 {
    2 * (32 - (v + 1).leading_zeros() - 1) + 1
}

/// Quantise the coefficients of one block (`coef`, raster order) with the multipliers `mf` (raster) and `qbits`, in
/// place. `scan` maps the block's coded positions (from `first`: 1 for an AC block) to raster positions. Returns the
/// number of non-zero levels.
#[allow(clippy::too_many_arguments)]
pub(crate) fn quantise(
    coef: &mut [i32],
    mf: &[u32],
    qbits: u32,
    scan: &[usize],
    first: usize,
    kind: Kind,
    states: &Contexts,
    cost: &CostTable,
) -> u32 {
    let n = scan.len().saturating_sub(first).min(64);
    // |coefficient| · MF of every coded position (at most 2^24 · 2^16), its sign, and the last one that rounds to a
    // level above zero
    let half = 1u64 << qbits.saturating_sub(1);
    let mut a = [0u64; 64];
    let mut neg = [false; 64];
    let mut last = None;
    for i in 0..n {
        let r = scan[first + i];
        let c = coef[r];
        a[i] = u64::from(c.unsigned_abs().min(0xff_ffff)) * u64::from(mf[r]);
        neg[i] = c < 0;
        if (a[i] + half) >> qbits > 0 {
            last = Some(i);
        }
        coef[r] = 0;
    }
    let Some(last) = last else { return 0 };
    let set = sets(kind);
    let sig_ctx = |i: usize| if kind == Kind::Luma8x8 { set.sig + SIG8X8_FRAME.get(i).copied().unwrap_or(0) as usize } else { set.sig + i };
    let last_ctx = |i: usize| if kind == Kind::Luma8x8 { set.last + LAST8X8.get(i).copied().unwrap_or(0) as usize } else { set.last + i };
    let scale = 2f64.powi(-(qbits as i32));
    let lam = LAMBDA_PER_BIT * RDOQ_LAMBDA / 256.0;
    // per position up to the last: the unrounded level, the level chosen with its squared error and its bits (level
    // bins and sign), and the bits of its significance (zero, non-zero) and last (no, yes) flags
    let mut y = [0f64; 64];
    let mut level = [0u32; 64];
    let mut d_l = [0f64; 64];
    let mut r_l = [0u32; 64];
    let mut flags = [[0u32; 4]; 64];
    // levels from the last coefficient back, with the level contexts' counts as the coder keeps them
    let (mut eq1, mut gt1) = (0usize, 0usize);
    for i in (0..=last).rev() {
        y[i] = a[i] as f64 * scale;
        if i + 1 < n {
            let (sc, lc) = (sig_ctx(i), last_ctx(i));
            flags[i] = [bin(states, cost, sc, false), bin(states, cost, sc, true), bin(states, cost, lc, false), bin(states, cost, lc, true)];
        }
        let [sig0, sig1, last0, _] = flags[i];
        let inc0 = if gt1 != 0 { 0 } else { (1 + eq1).min(4) };
        let ctx2 = set.abs + 5 + gt1.min(set.max_gt1);
        let level_bits = |l: u32| -> u32 {
            let mut b = 256 + bin(states, cost, set.abs + inc0, l > 1);
            if l > 1 {
                let u = (l - 1).min(14);
                b += (u - 1) * bin(states, cost, ctx2, true);
                if u < 14 {
                    b += bin(states, cost, ctx2, false);
                } else {
                    b += 256 * eg0_bits(l - 15);
                }
            }
            b
        };
        let mut best = (y[i] * y[i] + lam * f64::from(sig0), 0u32, 0u32);
        let hi = (y[i] + 0.5) as u32;
        for l in [hi, hi.saturating_sub(1)] {
            if l == 0 {
                continue;
            }
            let bits = level_bits(l);
            let j = (y[i] - f64::from(l)).powi(2) + lam * f64::from(bits + sig1 + last0);
            if j < best.0 {
                best = (j, l, bits);
            }
        }
        level[i] = best.1;
        d_l[i] = (y[i] - f64::from(best.1)).powi(2);
        r_l[i] = best.2;
        match best.1 {
            0 => {}
            1 => eq1 += 1,
            _ => gt1 += 1,
        }
    }
    // the last coefficient kept: the cost of coding up to position k (with k last) plus the error of dropping the rest.
    // An approximation: the level bits are those with the whole block's level contexts, which count the dropped levels
    // too. Pricing the levels anew for every k measured the same within 0.02 dB on natural 1080p clips.
    let cbf = |coded: bool| set.cbf.map_or(0, |c| bin(states, cost, c, coded));
    let zero: f64 = y[..=last].iter().map(|v| v * v).sum();
    let mut best = (zero + lam * f64::from(cbf(false)), None);
    let mut head = lam * f64::from(cbf(true));
    let mut tail = zero;
    for k in 0..=last {
        let [sig0, sig1, last0, last1] = flags[k];
        tail -= y[k] * y[k];
        if level[k] > 0 {
            let j = head + d_l[k] + lam * f64::from(r_l[k] + sig1 + last1) + tail;
            if j < best.0 {
                best = (j, Some(k));
            }
            head += d_l[k] + lam * f64::from(r_l[k] + sig1 + last0);
        } else {
            head += y[k] * y[k] + lam * f64::from(sig0);
        }
    }
    let Some(k) = best.1 else { return 0 };
    let mut nz = 0;
    for i in 0..=k {
        if level[i] > 0 {
            let r = scan[first + i];
            coef[r] = if neg[i] { -(level[i] as i32) } else { level[i] as i32 };
            nz += 1;
        }
    }
    nz
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::h264::encode::tables::{NUM_CTX, ZIGZAG4, ZIGZAG8, cabac_init_pb0};
    use crate::h264::encode::transform::{Deadzone, QuantTables, quant4, quant8};

    /// The model's cost of coding `levels` (scan order) of a block whose unrounded levels are `y`: squared error in
    /// quantiser steps plus lambda times the bits the quantiser prices them at.
    fn model_cost(y: &[f64], levels: &[i32], kind: Kind, states: &Contexts, cost: &CostTable) -> f64 {
        let n = y.len();
        let set = sets(kind);
        let sig_ctx = |i: usize| if kind == Kind::Luma8x8 { set.sig + SIG8X8_FRAME[i] as usize } else { set.sig + i };
        let last_ctx = |i: usize| if kind == Kind::Luma8x8 { set.last + LAST8X8[i] as usize } else { set.last + i };
        let d: f64 = y.iter().zip(levels).map(|(&y, &l)| (y - f64::from(l.unsigned_abs())).powi(2)).sum();
        let Some(last) = levels.iter().rposition(|&l| l != 0) else {
            return d + LAMBDA_PER_BIT * RDOQ_LAMBDA / 256.0 * f64::from(set.cbf.map_or(0, |c| bin(states, cost, c, false)));
        };
        let mut bits = set.cbf.map_or(0, |c| bin(states, cost, c, true));
        for i in 0..=last.min(n - 2) {
            bits += bin(states, cost, sig_ctx(i), levels[i] != 0);
            if levels[i] != 0 {
                bits += bin(states, cost, last_ctx(i), i == last);
            }
        }
        let (mut eq1, mut gt1) = (0usize, 0usize);
        for i in (0..=last).rev() {
            let l = levels[i].unsigned_abs();
            if l == 0 {
                continue;
            }
            let inc0 = if gt1 != 0 { 0 } else { (1 + eq1).min(4) };
            bits += 256 + bin(states, cost, set.abs + inc0, l > 1);
            if l > 1 {
                let ctx = set.abs + 5 + gt1.min(set.max_gt1);
                let u = (l - 1).min(14);
                bits += (u - 1) * bin(states, cost, ctx, true) + if u < 14 { bin(states, cost, ctx, false) } else { 256 * eg0_bits(l - 15) };
                gt1 += 1;
            } else {
                eq1 += 1;
            }
        }
        d + LAMBDA_PER_BIT * RDOQ_LAMBDA / 256.0 * f64::from(bits)
    }

    /// Random transform coefficients of a residual with `spread` per sample.
    fn block<const N: usize>(seed: &mut u32, spread: i32) -> [i32; N] {
        std::array::from_fn(|i| {
            *seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            let falloff = 1 + (i % 8 + i / 8) as i32;
            ((*seed >> 8) % (2 * spread as u32 + 1)) as i32 - spread / falloff
        })
    }

    #[test]
    fn levels_cost_less_than_deadzone_ones_and_never_round_up() {
        let qt = QuantTables::new();
        let cost = CostTable::new();
        let table: [(i8, i8); NUM_CTX] = cabac_init_pb0();
        let mut seed = 7;
        for qp in [18u8, 26, 34, 42] {
            let states = Contexts::init(&table, i32::from(qp));
            let (mut won4, mut won8, mut total) = (0, 0, 0);
            for _ in 0..300 {
                total += 1;
                let raw: [i32; 16] = block(&mut seed, 60 << (qp / 6));
                let (mf, qbits) = (&qt.mf4[(qp % 6) as usize], 15 + u32::from(qp / 6));
                let y: Vec<f64> = ZIGZAG4.iter().map(|&r| f64::from(raw[r].unsigned_abs()) * f64::from(mf[r]) / f64::from(1u32 << qbits)).collect();
                let (mut rd, mut dz) = (raw, raw);
                quantise(&mut rd, mf, qbits, &ZIGZAG4, 0, Kind::Luma4x4, &states, &cost);
                quant4(&mut dz, &qt, qp, Deadzone::INTER, false);
                let scan = |b: &[i32; 16]| ZIGZAG4.iter().map(|&r| b[r]).collect::<Vec<i32>>();
                for (&r, &q) in ZIGZAG4.iter().zip(&y) {
                    assert!(f64::from(rd[r].unsigned_abs()) <= q + 0.5, "qp {qp}: level {} for {q:.2}", rd[r]);
                    assert!(rd[r] == 0 || (rd[r] < 0) == (raw[r] < 0), "the sign follows the coefficient");
                }
                won4 += usize::from(
                    model_cost(&y, &scan(&rd), Kind::Luma4x4, &states, &cost) <= model_cost(&y, &scan(&dz), Kind::Luma4x4, &states, &cost) + 1e-9,
                );

                let raw: [i32; 64] = block(&mut seed, 240 << (qp / 6));
                let (mf, qbits) = (&qt.mf8[(qp % 6) as usize], 22 + u32::from(qp / 6));
                let y: Vec<f64> = ZIGZAG8.iter().map(|&r| f64::from(raw[r].unsigned_abs()) * f64::from(mf[r]) / f64::from(1u32 << qbits)).collect();
                let (mut rd, mut dz) = (raw, raw);
                quantise(&mut rd, mf, qbits, &ZIGZAG8, 0, Kind::Luma8x8, &states, &cost);
                quant8(&mut dz, &qt, qp, Deadzone::INTER);
                let scan = |b: &[i32; 64]| ZIGZAG8.iter().map(|&r| b[r]).collect::<Vec<i32>>();
                won8 += usize::from(
                    model_cost(&y, &scan(&rd), Kind::Luma8x8, &states, &cost) <= model_cost(&y, &scan(&dz), Kind::Luma8x8, &states, &cost) + 1e-9,
                );
            }
            // greedy, so not always optimal; deadzone rounding wins only now and then
            assert!(won4 * 100 >= total * 95 && won8 * 100 >= total * 95, "qp {qp}: 4x4 {won4}/{total}, 8x8 {won8}/{total}");
        }
    }

    #[test]
    fn a_block_that_rounds_to_zero_stays_zero() {
        let qt = QuantTables::new();
        let cost = CostTable::new();
        let states = Contexts::init(&cabac_init_pb0(), 30);
        // every coefficient a little under half a step at QP 30
        let mut c: [i32; 16] = std::array::from_fn(|r| (0.45 * f64::from(1u32 << 20) / f64::from(qt.mf4[0][r])) as i32);
        assert_eq!(quantise(&mut c, &qt.mf4[0], 20, &ZIGZAG4, 0, Kind::Luma4x4, &states, &cost), 0);
        assert_eq!(c, [0; 16]);
    }
}
