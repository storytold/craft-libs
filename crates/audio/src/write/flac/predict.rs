//! Subframe prediction (RFC 9639 §9.2.5–9.2.6) and residual coding (§9.2.7): the fixed polynomial
//! predictors, linear prediction from the windowed autocorrelation (Levinson–Durbin), and
//! partitioned Rice codes. Everything here only measures and chooses; [`super::frame`] writes.

/// Residuals must fit a 32-bit integer, leaving out its most negative value (§9.2.7.3).
const MAX_RESIDUAL: i64 = i32::MAX as i64;

/// A residual coded with partitioned Rice codes.
#[derive(Clone, Debug, PartialEq)]
pub struct Residual {
    /// Rice parameter per partition; `1 << order` partitions.
    pub params: Vec<u8>,
    pub partition_order: u8,
    /// Total bits of the residual section, coding method included.
    pub bits: u64,
    /// The folded residual after the warm-up samples.
    pub folded: Vec<u32>,
}

impl Residual {
    /// The 5-bit parameter method is needed when any parameter passes 14 (15 is the escape code).
    pub fn wide(&self) -> bool {
        self.params.iter().any(|&k| k > 14)
    }
}

/// How one channel of one block is coded.
#[derive(Clone, Debug, PartialEq)]
pub enum Subframe {
    Constant(i32),
    Verbatim,
    Fixed {
        order: u8,
        residual: Residual,
    },
    Lpc {
        coefs: Vec<i32>,
        precision: u8,
        shift: u8,
        residual: Residual,
    },
    /// `coded` is of the samples without their `bits` zero low bits, at that many bits fewer (§9.2.2).
    Wasted {
        bits: u8,
        coded: Box<Subframe>,
    },
}

/// Folded residual: 0, -1, 1, -2, 2 … → 0, 1, 2, 3, 4 ….
pub(super) fn fold(r: i64) -> u64 {
    if r >= 0 { (r as u64) << 1 } else { ((-r - 1) as u64) << 1 | 1 }
}

/// Bits of `n` folded values summing to `sum` with Rice parameter `k`: unary quotient, stop bit,
/// `k` low bits. The quotient total is approximated by `sum >> k`, exact up to the per-value
/// carries; [`rice_bits_exact`] gives the true cost for the chosen parameter.
fn rice_estimate(sum: u64, n: u64, k: u32) -> u64 {
    (sum >> k) + n * (u64::from(k) + 1)
}

fn rice_bits_exact(u: &[u32], k: u32) -> u64 {
    u.iter().map(|&v| u64::from(v >> k)).sum::<u64>() + u.len() as u64 * (u64::from(k) + 1)
}

/// The parameter for a partition of `n` folded values summing to `sum`.
fn param_for(sum: u64, n: u64) -> u32 {
    if n == 0 {
        return 0;
    }
    let mean = sum / n;
    let guess = if mean == 0 { 0 } else { 63 - mean.leading_zeros() };
    let mut best = (0u32, u64::MAX);
    for k in guess.saturating_sub(1)..=(guess + 1).min(30) {
        let b = rice_estimate(sum, n, k);
        if b < best.1 {
            best = (k, b);
        }
    }
    best.0
}

/// One partition while choosing the partition order.
#[derive(Clone, Copy)]
struct Part {
    sum: u64,
    n: u64,
    k: u32,
    bits: u64,
}

/// Choose the partition order and parameters for the residual of a block of `block` samples whose
/// first `order` samples are warm-up (`u` holds the folded residual after them).
///
/// The partition sums of the finest usable order are added pairwise for the coarser orders, and a
/// partition whose two halves chose the same parameter reuses their exact bit counts.
fn code_residual(u: Vec<u32>, block: usize, order: usize, max_partition_order: u8) -> Residual {
    let mut top = None;
    for po in 0..=max_partition_order {
        let parts = 1usize << po;
        if !block.is_multiple_of(parts) || block / parts <= order {
            break;
        }
        top = Some(po);
    }
    let Some(top) = top else { return Residual { params: vec![0], partition_order: 0, bits: u64::MAX, folded: u } };
    let len = block >> top;
    let mut finest = Vec::with_capacity(1 << top);
    let mut start = 0usize;
    for p in 0..1usize << top {
        let n = if p == 0 { len - order } else { len };
        let chunk = u.get(start..start + n).unwrap_or_default();
        let sum: u64 = chunk.iter().map(|&v| u64::from(v)).sum();
        let k = param_for(sum, n as u64);
        finest.push(Part { sum, n: n as u64, k, bits: rice_bits_exact(chunk, k) });
        start += n;
    }
    let mut levels = vec![finest];
    for po in (0..top).rev() {
        let len = block >> po;
        let Some(finer) = levels.last() else { break };
        let mut level = Vec::with_capacity(finer.len() / 2);
        let mut start = 0usize;
        for (p, &[a, b]) in finer.as_chunks::<2>().0.iter().enumerate() {
            // a and b: the two halves of partition p, one order finer
            let (sum, n) = (a.sum + b.sum, a.n + b.n);
            let k = param_for(sum, n);
            let bits = if a.k == k && b.k == k { a.bits + b.bits } else { rice_bits_exact(u.get(start..start + n as usize).unwrap_or_default(), k) };
            level.push(Part { sum, n, k, bits });
            start += if p == 0 { len - order } else { len };
        }
        levels.push(level);
    }
    levels.reverse();
    let mut best: Option<(usize, u64)> = None;
    for (po, level) in levels.iter().enumerate() {
        let wide = level.iter().any(|p| p.k > 14);
        let bits = level.iter().map(|p| p.bits).sum::<u64>() + 2 + 4 + level.len() as u64 * if wide { 5 } else { 4 };
        if best.is_none_or(|b| bits < b.1) {
            best = Some((po, bits));
        }
    }
    let (po, bits) = best.unwrap_or((0, u64::MAX));
    let params = levels.get(po).map_or_else(Vec::new, |l| l.iter().map(|p| p.k as u8).collect());
    Residual { params, partition_order: po as u8, bits, folded: u }
}

/// The folded residual of an order-`N` integer predictor (`c[0]` weighs the previous sample), or
/// None when a residual does not fit. Monomorphised per order so the dot product is unrolled.
fn predict_fold<const N: usize>(x: &[i32], c: &[i32], shift: u8, lpc: bool) -> Option<Vec<u32>> {
    let c: [i32; N] = c.try_into().ok()?;
    let mut out = Vec::with_capacity(x.len().saturating_sub(N));
    for w in x.windows(N + 1) {
        let mut p = 0i64;
        for j in 0..N {
            p += i64::from(c[j]) * i64::from(w[N - 1 - j]);
        }
        let r = i64::from(w[N]) - prediction(p >> shift, lpc)?;
        if r.abs() > MAX_RESIDUAL {
            return None;
        }
        out.push(fold(r) as u32);
    }
    Some(out)
}

/// A prediction to subtract. A linear prediction (`lpc`) must fit `i32`: larger ones are valid
/// FLAC, but symphonia adds the prediction to the residual as an `i32`, which panics in a debug
/// build (its overflow checks are on in apps without our profile override).
fn prediction(p: i64, lpc: bool) -> Option<i64> {
    if lpc { i32::try_from(p).ok().map(i64::from) } else { Some(p) }
}

fn predict_fold_any(x: &[i32], c: &[i32], shift: u8, lpc: bool) -> Option<Vec<u32>> {
    let mut out = Vec::with_capacity(x.len().saturating_sub(c.len()));
    for w in x.windows(c.len() + 1) {
        let p: i64 = c.iter().zip(w.iter().rev().skip(1)).map(|(&c, &s)| i64::from(c) * i64::from(s)).sum();
        let r = i64::from(*w.last()?) - prediction(p >> shift, lpc)?;
        if r.abs() > MAX_RESIDUAL {
            return None;
        }
        out.push(fold(r) as u32);
    }
    Some(out)
}

/// The folded residual of linear prediction with `c` (any order), or None when it does not fit.
pub fn lpc_fold(x: &[i32], c: &[i32], shift: u8) -> Option<Vec<u32>> {
    fold_with(x, c, shift, true)
}

fn fold_with(x: &[i32], c: &[i32], shift: u8, lpc: bool) -> Option<Vec<u32>> {
    match c.len() {
        0 => predict_fold::<0>(x, c, shift, lpc),
        1 => predict_fold::<1>(x, c, shift, lpc),
        2 => predict_fold::<2>(x, c, shift, lpc),
        3 => predict_fold::<3>(x, c, shift, lpc),
        4 => predict_fold::<4>(x, c, shift, lpc),
        5 => predict_fold::<5>(x, c, shift, lpc),
        6 => predict_fold::<6>(x, c, shift, lpc),
        7 => predict_fold::<7>(x, c, shift, lpc),
        8 => predict_fold::<8>(x, c, shift, lpc),
        9 => predict_fold::<9>(x, c, shift, lpc),
        10 => predict_fold::<10>(x, c, shift, lpc),
        11 => predict_fold::<11>(x, c, shift, lpc),
        12 => predict_fold::<12>(x, c, shift, lpc),
        _ => predict_fold_any(x, c, shift, lpc),
    }
}

/// The fixed polynomial predictors of RFC 9639 §9.2.5 as integer coefficients.
const FIXED: [&[i32]; 5] = [&[], &[1], &[2, -1], &[3, -3, 1], &[4, -6, 4, -1]];

/// The folded residual of fixed predictor `order` (0–4), or None when it does not fit.
pub fn fixed_fold(x: &[i32], order: usize) -> Option<Vec<u32>> {
    fold_with(x, FIXED.get(order)?, 0, false)
}

/// Tukey(0.5) window: flat in the middle half, raised-cosine tapers.
pub fn window(n: usize) -> Vec<f64> {
    let taper = (n / 4).max(1);
    (0..n)
        .map(|i| {
            let edge = i.min(n - 1 - i);
            if edge >= taper { 1.0 } else { 0.5 * (1.0 - (std::f64::consts::PI * edge as f64 / taper as f64).cos()) }
        })
        .collect()
}

/// Linear prediction coefficients of every order 1..=`max` (Levinson–Durbin on the windowed
/// autocorrelation), each with its prediction error; empty for a silent or degenerate block.
fn lpc_orders(x: &[i32], max: usize, w: &[f64]) -> Vec<(Vec<f64>, f64)> {
    let n = x.len();
    // a block of up to `max` samples gets the orders it has room for, the same ones at every level
    let max = max.min(n.saturating_sub(1));
    if max == 0 || w.len() != n {
        return Vec::new();
    }
    let s: Vec<f64> = x.iter().zip(w).map(|(&v, &w)| f64::from(v) * w).collect();
    let r: Vec<f64> = (0..=max).map(|lag| s.iter().zip(s.iter().skip(lag)).map(|(a, b)| a * b).sum()).collect();
    let Some(&r0) = r.first() else { return Vec::new() };
    if r0 <= 0.0 {
        return Vec::new();
    }
    let mut err = r0 * (1.0 + 1e-9);
    let mut a: Vec<f64> = Vec::new();
    let mut all = Vec::with_capacity(max);
    for i in 0..max {
        let ri = r.get(i + 1).copied().unwrap_or(0.0);
        let acc: f64 = a.iter().enumerate().map(|(j, &aj)| aj * r.get(i - j).copied().unwrap_or(0.0)).sum();
        let k = (ri - acc) / err;
        if !k.is_finite() {
            break;
        }
        let prev = a.clone();
        a.push(k);
        for j in 0..i {
            if let (Some(aj), Some(&p)) = (a.get_mut(j), prev.get(i - 1 - j)) {
                *aj -= k * p;
            }
        }
        err *= 1.0 - k * k;
        all.push((a.clone(), err));
        if err <= 0.0 {
            break;
        }
    }
    all
}

/// Estimated bits of `n` samples coded with linear prediction of order `order`, whose
/// Levinson–Durbin error is `err`: `0.5 * log2(err / 2n)` bits per residual, plus the warm-up
/// samples and coefficients. libFLAC ranks orders by the same estimate, but stops the per-residual
/// part at 0; this one lets it fall further, so that of the orders of a near-silent block (error
/// below `2n`) the one that predicts best still ranks first, not the lowest.
fn estimated_bits(err: f64, n: usize, order: usize, bps: u64, precision: u8) -> f64 {
    let per_residual = match err.partial_cmp(&0.0) {
        Some(std::cmp::Ordering::Greater) => 0.5 * (err / (2.0 * n as f64)).log2(),
        Some(std::cmp::Ordering::Equal) => 0.5 * (f64::MIN_POSITIVE / (2.0 * n as f64)).log2(),
        // a negative error is rounding gone wrong: never prefer that order
        _ => f64::INFINITY,
    };
    n.saturating_sub(order) as f64 * per_residual + (order as u64 * (bps + u64::from(precision))) as f64
}

/// A coded linear prediction: quantised coefficients, their shift and the residual.
type Lpc = (Vec<i32>, u8, Residual);

/// The linear predictions worth coding fully: every order up to `effort.max_lpc_order` ranked by
/// [`estimated_bits`], cheapest estimate first, then quantised and coded until `effort.lpc_coded`
/// of them fit, and the first one that fits among the orders up to each of `effort.lpc_also` (an
/// order whose coefficients or residuals do not fit gives its place to the next).
fn lpc_candidates(x: &[i32], bps: u64, precision: u8, effort: Effort, win: &[f64]) -> Vec<Lpc> {
    let n = x.len();
    let mut ranked: Vec<(f64, Vec<f64>)> = lpc_orders(x, effort.max_lpc_order, win)
        .into_iter()
        .map(|(coefs, err)| (estimated_bits(err, n, coefs.len(), bps, precision), coefs))
        .collect();
    // stable: on a tie the lower order stays first
    ranked.sort_by(|a, b| a.0.total_cmp(&b.0));
    // by order - 1: None until the order was tried, then whether it fits
    let mut coded: Vec<Option<Option<Lpc>>> = vec![None; effort.max_lpc_order];
    let limits = std::iter::once((effort.max_lpc_order, effort.lpc_coded)).chain(effort.lpc_also.iter().map(|&order| (order, 1)));
    for (up_to, count) in limits {
        let mut fitting = 0;
        for (_, coefs) in ranked.iter().filter(|(_, c)| c.len() <= up_to) {
            if fitting >= count {
                break;
            }
            let Some(slot) = coded.get_mut(coefs.len() - 1) else { continue };
            let result = slot.get_or_insert_with(|| {
                let (q, shift) = quantise(coefs, precision)?;
                let order = q.len();
                let r = lpc_fold(x, &q, shift)?;
                Some((q, shift, code_residual(r, n, order, effort.max_partition_order)))
            });
            if result.is_some() {
                fitting += 1;
            }
        }
    }
    coded.into_iter().flatten().flatten().collect()
}

/// Quantise coefficients to `precision`-bit integers with a right shift (0–15), carrying the
/// rounding error forward so the quantised filter stays close to the real one.
fn quantise(coefs: &[f64], precision: u8) -> Option<(Vec<i32>, u8)> {
    let cmax = coefs.iter().fold(0.0f64, |m, c| m.max(c.abs()));
    if !(cmax.is_finite() && cmax > 0.0) {
        return None;
    }
    let lim = (1i64 << (precision - 1)) - 1;
    // the largest shift that keeps the biggest coefficient inside the precision
    let log = cmax.log2().floor() as i32 + 1;
    let shift = (i32::from(precision) - 1 - log).clamp(0, 15);
    let scale = f64::from(1u32 << shift);
    let mut carry = 0.0;
    let mut q = Vec::with_capacity(coefs.len());
    for &c in coefs {
        carry += c * scale;
        let v = (carry.round() as i64).clamp(-lim - 1, lim);
        carry -= v as f64;
        q.push(v as i32);
    }
    Some((q, shift as u8))
}

/// Encoding effort, from the compression level.
#[derive(Clone, Copy, Debug)]
pub struct Effort {
    pub max_lpc_order: usize,
    pub max_partition_order: u8,
    pub stereo: bool,
    /// How many of the orders up to `max_lpc_order` are coded fully, best estimate first (see
    /// [`lpc_candidates`]); coding all of them is a little smaller and slower.
    pub lpc_coded: usize,
    /// Orders `n` for which the best estimate among the orders up to `n` is coded as well, whether
    /// or not it is among the first `lpc_coded`: they are the linear prediction a lower level
    /// codes, so this level never loses to it.
    pub lpc_also: &'static [usize],
}

impl Effort {
    pub fn level(level: u8) -> Effort {
        let (max_lpc_order, max_partition_order, stereo, lpc_coded, lpc_also): (_, _, _, _, &'static [usize]) = match level {
            0 => (0, 3, false, 0, &[]),
            1 | 2 => (0, 3, true, 0, &[]),
            3 => (6, 4, false, 1, &[]),
            4 => (8, 4, true, 1, &[]),
            5 => (8, 5, true, 1, &[]),
            6 => (8, 6, true, 1, &[]),
            7 => (12, 6, true, 1, &[]),
            // the smallest level: the three best estimates (they hold level 7's one) and the best
            // of the orders up to 8 and up to 6 (levels 3-6), so it codes all that levels 3-7 code
            _ => (12, 6, true, 3, &[8, 6]),
        };
        Effort { max_lpc_order, max_partition_order, stereo, lpc_coded, lpc_also }
    }
}

/// The cheapest coding of one channel of `bps`-bit samples, and its size in bits.
pub fn choose(x: &[i32], bps: u8, effort: Effort, win: &[f64]) -> (Subframe, u64) {
    let n = x.len();
    let b = u64::from(bps);
    let head = 8; // zero bit, type, wasted-bits flag
    let first = x.first().copied().unwrap_or(0);
    if x.iter().all(|&v| v == first) {
        return (Subframe::Constant(first), head + b);
    }
    // not constant, so not all zero: at least one bit per sample stays
    let wasted = x.iter().fold(0, |bits, &v| bits | v).trailing_zeros();
    if wasted > 0 {
        let shifted: Vec<i32> = x.iter().map(|&v| v >> wasted).collect();
        let (coded, bits) = choose(&shifted, bps - wasted as u8, effort, win);
        return (Subframe::Wasted { bits: wasted as u8, coded: Box::new(coded) }, bits + u64::from(wasted));
    }
    let mut best = (Subframe::Verbatim, head + n as u64 * b);
    let mut consider = |sub: Subframe, bits: u64| {
        if bits < best.1 {
            best = (sub, bits);
        }
    };
    for order in 0..=4usize.min(n.saturating_sub(1)) {
        let Some(r) = fixed_fold(x, order) else { continue };
        let residual = code_residual(r, n, order, effort.max_partition_order);
        let bits = head + order as u64 * b + residual.bits;
        consider(Subframe::Fixed { order: order as u8, residual }, bits);
    }
    // 15-bit coefficients, fewer for short blocks (their side information weighs more)
    let precision: u8 = if n <= 1152 { 12 } else { 15 };
    for (q, shift, residual) in lpc_candidates(x, b, precision, effort, win) {
        let bits = head + q.len() as u64 * (b + u64::from(precision)) + 4 + 5 + residual.bits;
        consider(Subframe::Lpc { coefs: q, precision, shift, residual }, bits);
    }
    best
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Two tones and a little noise, from a fixed seed.
    fn tones(n: usize) -> Vec<i32> {
        let mut seed = 1u32;
        (0..n)
            .map(|i| {
                seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                let t = i as f64;
                let noise = f64::from(seed >> 24) - 128.0;
                ((t * 0.31).sin() * 9000.0 + (t * 0.77).sin() * 6000.0 + noise * 0.2) as i32
            })
            .collect()
    }

    /// Levels 3-7 code only the order with the best estimate and level 8 a few, not every order
    /// they search: coding them all took over a third of the encoding time.
    #[test]
    fn only_the_best_estimated_orders_are_coded_fully() {
        let x = tones(4096);
        let win = window(x.len());
        let estimates: Vec<(f64, usize)> =
            lpc_orders(&x, 12, &win).into_iter().map(|(c, err)| (estimated_bits(err, x.len(), c.len(), 16, 15), c.len())).collect();
        let best = estimates.iter().take(8).min_by(|a, b| a.0.total_cmp(&b.0)).map(|e| e.1);
        let five: Vec<usize> = lpc_candidates(&x, 16, 15, Effort::level(5), &win).iter().map(|c| c.0.len()).collect();
        assert_eq!(five, best.into_iter().collect::<Vec<_>>(), "estimates {estimates:?}");
        let eight = lpc_candidates(&x, 16, 15, Effort::level(8), &win);
        assert!(eight.len() > five.len() && eight.len() < estimates.len(), "level 8 coded {} orders", eight.len());
    }

    #[test]
    fn linear_prediction_beats_the_fixed_predictors() {
        let x = tones(4096);
        let effort = Effort::level(5);
        let (_, lpc) = choose(&x, 16, effort, &window(x.len()));
        let (_, fixed) = choose(&x, 16, Effort { max_lpc_order: 0, ..effort }, &window(x.len()));
        assert!(lpc < fixed * 4 / 5, "lpc {lpc} fixed {fixed}");
    }

    /// Noise through six resonances, from a fixed seed: a block whose best estimated order among
    /// the first eight is not among the best three of twelve.
    fn resonant(seed: u32) -> Vec<i32> {
        let mut state = seed.wrapping_mul(2_654_435_761).wrapping_add(1);
        let mut noise = move || {
            state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            f64::from(state >> 8) / f64::from(1u32 << 24) - 0.5
        };
        // the denominator of the filter: the product of one second-order section per resonance
        let mut a = vec![1.0f64];
        for _ in 0..6 {
            let (radius, angle) = (0.6 + 0.38 * (noise() + 0.5), std::f64::consts::PI * (noise() + 0.5));
            let mut next = vec![0.0; a.len() + 2];
            for (i, v) in a.iter().enumerate() {
                next[i] += v;
                next[i + 1] -= 2.0 * radius * angle.cos() * v;
                next[i + 2] += radius * radius * v;
            }
            a = next;
        }
        let mut y = vec![0.0f64; 64 + 4096];
        for t in 0..y.len() {
            let past: f64 = a.iter().enumerate().skip(1).filter(|(k, _)| *k <= t).map(|(k, c)| c * y[t - k]).sum();
            y[t] = 3000.0 * noise() - past;
        }
        y[64..].iter().map(|&v| (v / 4.0) as i32).collect()
    }

    /// Level 8 codes every linear prediction a lower level codes, so no lower level makes a block
    /// smaller than it does.
    #[test]
    fn level_8_codes_what_the_lower_levels_code() {
        let x = resonant(111);
        let win = window(x.len());
        let orders = |level| -> Vec<usize> { lpc_candidates(&x, 16, 15, Effort::level(level), &win).iter().map(|c| c.0.len()).collect() };
        let eight = orders(8);
        for level in 3..8 {
            let lower = orders(level);
            assert!(lower.iter().all(|o| eight.contains(o)), "level {level} codes orders {lower:?}, level 8 {eight:?}");
            assert!(choose(&x, 16, Effort::level(8), &win).1 <= choose(&x, 16, Effort::level(level), &win).1, "level {level}");
        }
        // a final block of ten samples: level 3 has room for order 6, so level 8 must code it too
        let tail = &x[..10];
        let tail_orders = |level| lpc_candidates(tail, 16, 12, Effort::level(level), &window(10)).len();
        assert!(tail_orders(3) > 0 && tail_orders(8) > 0, "{} {}", tail_orders(3), tail_orders(8));
    }

    /// A block that a higher order predicts better is coded with it, though every order's
    /// estimate falls below one bit per sample: the best order ranks first, not the lowest.
    #[test]
    fn a_near_silent_block_keeps_its_best_order() {
        let pattern = [1, -1, 0, 1, 1, 0, -1, 0];
        let x: Vec<i32> = (0..4096).map(|i| pattern[i % pattern.len()]).collect();
        let win = window(x.len());
        let effort = Effort::level(5);
        let (sub, bits) = choose(&x, 16, effort, &win);
        let (_, order_1) = choose(&x, 16, Effort { max_lpc_order: 1, ..effort }, &win);
        assert!(matches!(&sub, Subframe::Lpc { coefs, .. } if coefs.len() > 1), "coded as {sub:?}");
        assert!(bits < order_1, "{bits} bits, {order_1} with order 1 at most");
    }
}
